pub mod cache;
pub mod parsers;
pub mod types;

use crate::files::{read_raw_file, text_from_buffer};
use crate::lang::is_symbol_source;
use crate::search::list_files;
use crate::types::{
    CallHierarchy, DefinitionRequest, HoverRange, HoverResult, IndexStatus, ReferenceResult,
    SearchMatch, SearchResult, SymbolInfo, SymbolLocation, TypeHierarchy,
};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;
use tauri::{AppHandle, Emitter};

const MAX_FILE_SIZE: u64 = 1_600_000;
const MAX_FILES: usize = 30_000;

#[derive(Debug, Clone)]
pub struct CallerLink {
    /// 同一文件的所有调用点共用一份路径，避免每个调用点各自分配一个字符串。
    pub file: Arc<str>,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub struct SubtypeLink {
    pub file: String,
    pub name: String,
    pub line: u32,
    pub column: u32,
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct FileRecord {
    pub path: String,
    pub mtime_ms: f64,
    pub size: u64,
    /// 符号表里的同一份 Arc。parsed.symbols 只在插入时用，之后清空，
    /// 否则每个符号的字符串会在内存里存两遍。
    pub symbols: Vec<Arc<SymbolInfo>>,
    pub parsed: types::ParsedFile,
}

#[derive(Default)]
pub struct IndexState {
    pub root: Option<PathBuf>,
    pub generation: u64,
    /// 扫描阶段顺带记录的全部文件，供命令面板复用，避免二次遍历工作区。
    /// Arc：每次搜索、引用查询都要拿一份，整份克隆几十万条字符串太贵；增量维护时才写时复制。
    pub all_files: Arc<Vec<String>>,
    pub files_ready: bool,
    pub files: HashMap<String, FileRecord>,
    /// by_name 与 all 共享同一份符号：每个符号只存一次，两张表里各放一个 Arc。
    pub by_name: HashMap<String, Vec<Arc<SymbolInfo>>>,
    pub by_base: HashMap<String, Vec<String>>,
    pub all: Vec<Arc<SymbolInfo>>,
    /// tsconfig / jsconfig `paths` 别名：`(路径模式, 工作区相对目标模式)`。
    pub aliases: Vec<(String, String)>,
    /// 父类型简单名 → 直接子类型。和符号表一起增减。
    pub subtypes: HashMap<String, Vec<SubtypeLink>>,
    /// 被调名字 → 调用出现的位置。查询时再归到包住它的方法上。
    pub callers: HashMap<String, Vec<CallerLink>>,
    pub status: IndexStatus,
}


/// tsconfig / jsconfig 允许注释和尾随逗号，交给 JSON 解析器之前先去掉。
fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if ch == '\\' {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            } else if ch == '"' {
                in_string = false;
            }
        } else {
            match ch {
                '"' => {
                    in_string = true;
                    out.push(ch);
                }
                '/' if chars.peek() == Some(&'/') => {
                    chars.next();
                    for comment in chars.by_ref() {
                        if comment == '\n' {
                            out.push('\n');
                            break;
                        }
                    }
                }
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    while let Some(comment) = chars.next() {
                        if comment == '*' && chars.peek() == Some(&'/') {
                            chars.next();
                            break;
                        }
                    }
                }
                ',' if chars
                    .clone()
                    .find(|next| !next.is_whitespace())
                    .map(|next| next == '}' || next == ']')
                    == Some(true) => {}
                _ => out.push(ch),
            }
        }
    }
    out
}

/// 读取 tsconfig / jsconfig 的 `paths`，相对 `baseUrl` 换算成工作区相对路径。
fn load_path_aliases(root: &Path) -> Vec<(String, String)> {
    for name in ["tsconfig.json", "jsconfig.json"] {
        let Ok(text) = fs::read_to_string(root.join(name)) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&strip_jsonc(&text)) else {
            continue;
        };
        let options = &value["compilerOptions"];
        let base = options["baseUrl"].as_str().map(normalize_rel).unwrap_or_default();
        let mut aliases = Vec::new();
        if let Some(paths) = options["paths"].as_object() {
            for (pattern, targets) in paths {
                let Some(target) = targets.as_array().and_then(|list| list.first()).and_then(|item| item.as_str())
                else {
                    continue;
                };
                // 工作区之外的目标不在索引里。
                if Path::new(target).is_absolute() {
                    continue;
                }
                aliases.push((pattern.clone(), normalize_rel(&format!("{base}/{target}"))));
            }
        }
        if !aliases.is_empty() {
            return aliases;
        }
    }
    Vec::new()
}

fn emit_status(app: &AppHandle, state: &IndexState) {
    let _ = app.emit("index:status", state.status.clone());
}

fn metadata_mtime(path: &Path) -> Option<(f64, u64)> {
    let metadata = fs::metadata(path).ok()?;
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as f64)
        .unwrap_or(0.0);
    Some((mtime, metadata.len()))
}

/// 切换或重开工作区时清空所有按文件登记的表。subtypes、callers 也要清：
/// 否则旧工作区里同名路径的调用点和子类型会串到新工作区，重开同一个工作区还会让调用点重复。
fn reset_tables(state: &mut IndexState) {
    state.files.clear();
    state.by_name.clear();
    state.by_base.clear();
    state.all.clear();
    state.subtypes.clear();
    state.callers.clear();
}

/// 读盘并解析一批文件。不碰索引状态，所以可以不持锁并行执行。
fn parse_batch(root: &Path, batch: &[String]) -> Vec<FileRecord> {
    batch
        .par_iter()
        .filter_map(|file| {
            let abs_path = root.join(file);
            let (mtime, size) = metadata_mtime(&abs_path)?;
            if size > MAX_FILE_SIZE {
                return None;
            }
            let raw = read_raw_file(&abs_path, MAX_FILE_SIZE as usize).ok()?;
            if raw.binary {
                return None;
            }
            let text = text_from_buffer(&raw.buffer);
            Some(FileRecord {
                path: file.clone(),
                mtime_ms: mtime,
                size,
                symbols: Vec::new(),
                parsed: parse_guarded(file, &text)?,
            })
        })
        .collect()
}

pub fn start_indexing(
    app: AppHandle,
    index: Arc<Mutex<IndexState>>,
    root: PathBuf,
    cache_dir: PathBuf,
) {
    let generation = {
        let mut state = crate::state::lock(&index);
        state.generation += 1;
        state.root = Some(root.clone());
        state.aliases = load_path_aliases(&root);
        state.all_files = Arc::new(Vec::new());
        state.files_ready = false;
        reset_tables(&mut state);
        state.status = IndexStatus {
            phase: "scanning".into(),
            ..Default::default()
        };
        emit_status(&app, &state);
        state.generation
    };

    std::thread::spawn(move || {
        let all_files = list_files(&root);
        let mut candidates: Vec<String> = all_files
            .iter()
            .filter(|file| is_symbol_source(file))
            .cloned()
            .collect();
        // 刚好等于上限不算截断，只有真的被截掉才报。
        let truncated = candidates.len() > MAX_FILES;
        candidates.truncate(MAX_FILES);
        {
            let mut state = crate::state::lock(&index);
            if state.generation != generation {
                return;
            }
            state.all_files = Arc::new(all_files);
            state.files_ready = true;
            state.status.phase = "indexing".into();
            state.status.files_total = candidates.len();
            state.status.truncated = truncated;
            emit_status(&app, &state);
        }

        let batch_size = 96;
        let mut done = 0usize;
        let mut last_emit = std::time::Instant::now();
        // 解析结果按工作区缓存到磁盘：重开时没变的文件直接复用，不再读盘重解析。
        let cache_path = cache::cache_path(&cache_dir, &root);
        let mut cached = cache::load(&cache_path, &root).unwrap_or_default();
        let mut writer = cache::Writer::create(&cache_path, &root);
        for batch in candidates.chunks(batch_size) {
            {
                let state = crate::state::lock(&index);
                if state.generation != generation {
                    return;
                }
            }
            let (reused, pending) = take_cached(&root, batch, &mut cached);
            let parsed_records = parse_batch(&root, &pending);
            {
                let mut state = crate::state::lock(&index);
                if state.generation != generation {
                    return;
                }
                for record in reused {
                    // 缓存读回的记录已经带着符号表，直接装进索引。
                    if let Some(writer) = writer.as_mut() {
                        writer.write(&record);
                    }
                    insert_prebuilt(&mut state, record);
                }
                for mut record in parsed_records {
                    record.symbols = build_symbols(&record);
                    record.parsed.symbols = Vec::new();
                    if let Some(writer) = writer.as_mut() {
                        writer.write(&record);
                    }
                    insert_prebuilt(&mut state, record);
                }
                done += batch.len();
                state.status.files_done = done.min(state.status.files_total);
                state.status.symbols = state.all.len();
                // 大工作区会有上百个批次，按时间节流，避免 IPC 与界面刷新被刷屏。
                if last_emit.elapsed().as_millis() >= 120
                    || state.status.files_done == state.status.files_total
                {
                    emit_status(&app, &state);
                    last_emit = std::time::Instant::now();
                }
            }
            std::thread::yield_now();
        }
        if let Some(writer) = writer {
            writer.finish();
        }
        cache::prune(&cache_dir, &cache_path);

        let mut state = crate::state::lock(&index);
        if state.generation != generation {
            return;
        }
        state.status.phase = "ready".into();
        state.status.files_done = state.status.files_total;
        state.status.symbols = state.all.len();
        emit_status(&app, &state);
    });
}

/// 一批文件里，时间戳和大小都没变的直接从缓存复用，剩下的才读盘解析。
fn take_cached(
    root: &Path,
    batch: &[String],
    cached: &mut HashMap<String, cache::CachedFile>,
) -> (Vec<FileRecord>, Vec<String>) {
    let mut reused = Vec::new();
    let mut pending = Vec::new();
    for path in batch {
        let Some(entry) = cached.remove(path) else {
            pending.push(path.clone());
            continue;
        };
        let same_stamp = metadata_mtime(&root.join(path))
            .is_some_and(|(mtime, size)| (entry.mtime_ms - mtime).abs() < 1.0 && entry.size == size);
        if same_stamp {
            reused.push(FileRecord {
                path: path.clone(),
                mtime_ms: entry.mtime_ms,
                size: entry.size,
                symbols: entry.symbols,
                parsed: entry.parsed,
            });
        } else {
            pending.push(path.clone());
        }
    }
    (reused, pending)
}

fn base_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(path)
        .to_lowercase()
}

fn symbol_info(
    file: &Arc<str>,
    language: &'static str,
    package_name: Option<&Arc<str>>,
    symbol: &types::ParsedSymbol,
) -> SymbolInfo {
    SymbolInfo {
        name: symbol.name.clone(),
        kind: crate::types::static_kind(&symbol.kind),
        file: Arc::clone(file),
        line: symbol.line,
        column: symbol.column,
        end_line: symbol.end_line,
        end_column: symbol.end_column,
        container: symbol.container.as_deref().map(Box::from),
        signature: Box::from(symbol.signature.as_str()),
        doc: symbol.doc.as_deref().map(Box::from),
        language,
        package_name: package_name.cloned(),
        depth: symbol.depth,
    }
}

/// 解析结果转成符号表项；路径、语言、包名都按文件只算一次。
fn build_symbols(record: &FileRecord) -> Vec<Arc<SymbolInfo>> {
    let file: Arc<str> = Arc::from(record.path.as_str());
    let language = crate::types::static_language(&record.parsed.language);
    let package_name: Option<Arc<str>> = record.parsed.package_name.as_deref().map(Arc::from);
    record
        .parsed
        .symbols
        .iter()
        .map(|symbol| Arc::new(symbol_info(&file, language, package_name.as_ref(), symbol)))
        .collect()
}

/// 调用方保证这个路径此刻不在索引里：初次建索引，或者已经批量摘除过。
fn insert_record(state: &mut IndexState, record: FileRecord) {
    let mut record = record;
    record.symbols = build_symbols(&record);
    record.parsed.symbols = Vec::new();
    insert_prebuilt(state, record);
}

/// record.symbols 必须已经建好、parsed.symbols 已经清空。
/// 初次解析和缓存读回都走这里，缓存因此不必再逐字段克隆一遍符号。
fn insert_prebuilt(state: &mut IndexState, mut record: FileRecord) {
    let base = base_name(&record.path);
    state
        .by_base
        .entry(base)
        .or_default()
        .push(record.path.clone());
    let symbols = std::mem::take(&mut record.symbols);
    for info in &symbols {
        state
            .by_name
            .entry(info.name.clone())
            .or_default()
            .push(Arc::clone(info));
        state.all.push(Arc::clone(info));
    }
    for (name, parents) in &record.parsed.relations {
        let Some(symbol) = symbols
            .iter()
            .find(|symbol| symbol.name == *name && is_type_kind(symbol.kind))
        else {
            continue;
        };
        let link = SubtypeLink {
            file: record.path.clone(),
            name: name.clone(),
            line: symbol.line,
            column: symbol.column,
            kind: symbol.kind.to_string(),
        };
        for parent in parents {
            state.subtypes.entry(parent.clone()).or_default().push(link.clone());
        }
    }
    let file: Arc<str> = Arc::from(record.path.as_str());
    for (line, name) in &record.parsed.calls {
        // entry(name.clone()) 对已有的名字也会白分配一次，先查再插。
        if !state.callers.contains_key(name.as_str()) {
            state.callers.insert(name.clone(), Vec::new());
        }
        let list = state.callers.get_mut(name.as_str()).unwrap();
        if list.len() < 240 {
            list.push(CallerLink {
                file: Arc::clone(&file),
                line: *line,
            });
        }
    }
    // 调用点已经进了 callers 表。文件记录里只留去重后的名字，摘除这个文件时按名字回头清理。
    let distinct: Vec<(u32, String)> = {
        let mut seen: HashSet<&str> = HashSet::new();
        record
            .parsed
            .calls
            .iter()
            .filter(|(_, name)| seen.insert(name.as_str()))
            .map(|(_, name)| (0, name.clone()))
            .collect()
    };
    record.parsed.calls = distinct;
    record.symbols = symbols;
    state.files.insert(record.path.clone(), record);
}

/// 按批摘除文件。只清理这些文件自己涉及的名字，不再整表扫描 callers / subtypes；
/// 一次改动几百个文件（切分支、pull）时，逐个文件整表扫描会把索引锁占上好几秒。
fn remove_files(state: &mut IndexState, paths: impl IntoIterator<Item = String>) {
    let mut removed: Vec<String> = Vec::new();
    let mut symbol_names: HashSet<String> = HashSet::new();
    let mut call_names: HashSet<String> = HashSet::new();
    let mut parent_names: HashSet<String> = HashSet::new();
    for path in paths {
        let Some(record) = state.files.remove(&path) else {
            continue;
        };
        for symbol in &record.symbols {
            symbol_names.insert(symbol.name.clone());
        }
        for (_, name) in &record.parsed.calls {
            call_names.insert(name.clone());
        }
        for (_, parents) in &record.parsed.relations {
            parent_names.extend(parents.iter().cloned());
        }
        let base = base_name(&record.path);
        if let Some(list) = state.by_base.get_mut(&base) {
            list.retain(|item| item != &path);
            if list.is_empty() {
                state.by_base.remove(&base);
            }
        }
        removed.push(path);
    }
    if removed.is_empty() {
        return;
    }
    // 删一两个文件时直接比字符串，比给整张符号表逐个算哈希快。
    let removed_set: Option<HashSet<&str>> = (removed.len() > 8)
        .then(|| removed.iter().map(|path| path.as_str()).collect());
    let is_removed = |file: &str| match &removed_set {
        Some(set) => set.contains(file),
        None => removed.iter().any(|path| path == file),
    };
    for name in &parent_names {
        if let Some(list) = state.subtypes.get_mut(name) {
            list.retain(|item| !is_removed(&item.file));
            if list.is_empty() {
                state.subtypes.remove(name);
            }
        }
    }
    for name in &call_names {
        if let Some(list) = state.callers.get_mut(name) {
            list.retain(|item| !is_removed(&item.file));
            if list.is_empty() {
                state.callers.remove(name);
            }
        }
    }
    for name in &symbol_names {
        if let Some(list) = state.by_name.get_mut(name) {
            list.retain(|item| !is_removed(&item.file));
            if list.is_empty() {
                state.by_name.remove(name);
            }
        }
    }
    state.all.retain(|item| !is_removed(&item.file));
}

/// watcher 事件增量维护文件清单，让搜索与命令面板复用的缓存始终新鲜。
fn maintain_all_files(state: &mut IndexState, path: &str, abs_path: &Path) {
    if path.is_empty() {
        return;
    }
    // 与 list_files 的 follow_links(false) 保持一致：符号链接不算文件。
    let files = Arc::make_mut(&mut state.all_files);
    match fs::symlink_metadata(abs_path) {
        Ok(meta) if meta.is_file() => {
            if let Err(pos) = files.binary_search_by(|probe| probe.as_str().cmp(path)) {
                files.insert(pos, path.to_string());
            }
        }
        Ok(meta) if meta.is_dir() => {
            // 目录新建/改名未必伴随每个子文件的事件，重扫该子树补齐。
            let prefix = format!("{path}/");
            files.retain(|file| !file.starts_with(&prefix));
            for sub in list_files(abs_path) {
                let full = format!("{prefix}{sub}");
                if let Err(pos) = files.binary_search(&full) {
                    files.insert(pos, full);
                }
            }
        }
        _ => {
            let prefix = format!("{path}/");
            files.retain(|file| file != path && !file.starts_with(&prefix));
        }
    }
}

/// 一批文件系统事件要对索引做什么，只读索引状态就能算出来。
struct PreparedChanges {
    aliases: bool,
    paths: Vec<String>,
    /// 所在目录已经不存在的、已建索引的文件。
    gone: Vec<String>,
    /// 仍然存在的目录：目录新建、改名、检出替换只上报目录自身，需要重新列出里面的文件。
    scan_dirs: Vec<String>,
    /// 需要和磁盘对账的符号源文件。
    candidates: std::collections::BTreeSet<String>,
    /// 候选文件在索引里记录的 (mtime, size)，用来跳过没变的文件。
    stamps: HashMap<String, (f64, u64)>,
}

enum Outcome {
    Unchanged,
    Remove,
    // FileRecord 带着整份解析结果，直接放进枚举会让每个 Unchanged 也占两百多字节。
    Update(Box<FileRecord>),
}

fn prepare_changes(state: &IndexState, root: &Path, paths: &[String]) -> PreparedChanges {
    let mut prepared = PreparedChanges {
        aliases: paths
            .iter()
            .any(|path| path == "tsconfig.json" || path == "jsconfig.json"),
        paths: paths.to_vec(),
        gone: Vec::new(),
        scan_dirs: Vec::new(),
        candidates: std::collections::BTreeSet::new(),
        stamps: HashMap::new(),
    };
    for path in paths {
        if is_symbol_source(path) {
            prepared.candidates.insert(path.clone());
            continue;
        }
        let abs = root.join(path);
        // 普通文件下面不可能有已建索引的子文件，不必为它扫描整个索引。
        if fs::symlink_metadata(&abs).map(|meta| meta.is_file()).unwrap_or(false) {
            continue;
        }
        let prefix = format!("{path}/");
        let indexed = state.files.keys().filter(|file| file.starts_with(&prefix));
        if abs.is_dir() {
            prepared.scan_dirs.push(path.clone());
            prepared.candidates.extend(indexed.cloned());
        } else {
            prepared.gone.extend(indexed.cloned());
        }
    }
    for path in &prepared.candidates {
        if let Some(record) = state.files.get(path) {
            prepared
                .stamps
                .insert(path.clone(), (record.mtime_ms, record.size));
        }
    }
    prepared
}

/// 单个文件与磁盘对账：没变则跳过，变了重新解析，消失了则移除。不碰索引状态，可以并行、不持锁。
fn evaluate_file(root: &Path, path: &str, known: Option<(f64, u64)>) -> Outcome {
    let abs_path = root.join(path);
    let Some((mtime, size)) = metadata_mtime(&abs_path) else {
        return Outcome::Remove;
    };
    // 只看 mtime 会漏掉 cp -p / rsync -a 这类保留时间戳的替换，同时比较大小更稳。
    if let Some((known_mtime, known_size)) = known {
        if (known_mtime - mtime).abs() < 1.0 && known_size == size {
            return Outcome::Unchanged;
        }
    }
    if size > MAX_FILE_SIZE {
        return Outcome::Remove;
    }
    let Ok(raw) = read_raw_file(&abs_path, MAX_FILE_SIZE as usize) else {
        return Outcome::Unchanged;
    };
    if raw.binary {
        // 文本文件变成二进制后，旧符号不能继续留在索引里。
        return Outcome::Remove;
    }
    let text = text_from_buffer(&raw.buffer);
    match parse_guarded(path, &text) {
        Some(parsed) => Outcome::Update(Box::new(FileRecord {
            path: path.to_string(),
            mtime_ms: mtime,
            size,
            symbols: Vec::new(),
            parsed,
        })),
        None => Outcome::Unchanged,
    }
}

/// 解析器对奇怪输入出过 panic。放任它会带走建索引线程或 watcher 线程，
/// 索引就永远停在"正在索引"；这里把它限制在单个文件上。
fn parse_guarded(path: &str, text: &str) -> Option<types::ParsedFile> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parsers::parse_file(path, text))).ok()
}

fn resolve_changes(root: &Path, prepared: &PreparedChanges) -> Vec<(String, Outcome)> {
    let mut candidates = prepared.candidates.clone();
    for dir in &prepared.scan_dirs {
        for file in list_files(&root.join(dir)) {
            let rel = format!("{dir}/{file}");
            if is_symbol_source(&rel) {
                candidates.insert(rel);
            }
        }
    }
    let candidates: Vec<String> = candidates.into_iter().collect();
    candidates
        .into_par_iter()
        .map(|path| {
            let outcome = evaluate_file(root, &path, prepared.stamps.get(&path).copied());
            (path, outcome)
        })
        .collect()
}

fn commit_changes(
    state: &mut IndexState,
    root: &Path,
    prepared: &PreparedChanges,
    outcomes: Vec<(String, Outcome)>,
) {
    if prepared.aliases {
        state.aliases = load_path_aliases(root);
    }
    if state.files_ready {
        for path in &prepared.paths {
            maintain_all_files(state, path, &root.join(path));
        }
    }
    let mut stale: Vec<String> = prepared.gone.clone();
    let mut updates = Vec::new();
    for (path, outcome) in outcomes {
        match outcome {
            Outcome::Unchanged => {}
            Outcome::Remove => stale.push(path),
            Outcome::Update(record) => {
                stale.push(path);
                updates.push(*record);
            }
        }
    }
    remove_files(state, stale);
    for record in updates {
        insert_record(state, record);
    }
}

/// 读盘和解析不持索引锁：这期间跳转、悬停、符号搜索照常响应，只有最后合并结果那一小段要拿锁。
pub fn invalidate(app: &AppHandle, index: &Arc<Mutex<IndexState>>, paths: &[String]) {
    let (root, generation, prepared) = {
        let state = crate::state::lock(index);
        let Some(root) = state.root.clone() else {
            return;
        };
        let prepared = prepare_changes(&state, &root, paths);
        (root, state.generation, prepared)
    };
    let outcomes = resolve_changes(&root, &prepared);
    let mut state = crate::state::lock(index);
    if state.generation != generation {
        return;
    }
    commit_changes(&mut state, &root, &prepared, outcomes);
    state.status.symbols = state.all.len();
    emit_status(app, &state);
}

#[cfg(test)]
fn apply_changes(state: &mut IndexState, root: &Path, paths: &[String]) {
    let prepared = prepare_changes(state, root, paths);
    let outcomes = resolve_changes(root, &prepared);
    commit_changes(state, root, &prepared, outcomes);
}

fn is_type_kind(kind: &str) -> bool {
    matches!(
        kind,
        "class"
            | "interface"
            | "enum"
            | "record"
            | "annotation"
            | "struct"
            | "trait"
            | "type"
            | "component"
            | "object"
    )
}

/// 嵌套类型的 container 是 `Outer.Inner`；按类型名比较成员时只看最后一段。
fn container_named(container: Option<&str>, name: &str) -> bool {
    container.is_some_and(|value| value == name || value.rsplit('.').next() == Some(name))
}

/// 跳转高亮落在名字上，而不是整段方法体。
fn location(symbol: &SymbolInfo) -> SymbolLocation {
    SymbolLocation {
        file: symbol.file.to_string(),
        line: symbol.line,
        column: symbol.column,
        end_line: symbol.line,
        end_column: symbol.column + symbol.name.encode_utf16().count() as u32,
        preview: symbol.signature.to_string(),
        kind: symbol.kind.to_string(),
        container: symbol.container.as_deref().map(str::to_string),
        signature: Some(symbol.signature.to_string()),
    }
}

fn file_location(file: &str) -> SymbolLocation {
    SymbolLocation {
        file: file.to_string(),
        line: 1,
        column: 1,
        end_line: 1,
        end_column: 1,
        preview: file.to_string(),
        kind: "file".into(),
        container: None,
        signature: None,
    }
}

pub fn extract_word(line: &str, column: u32) -> String {
    if line.is_empty() {
        return String::new();
    }
    let target = (column.saturating_sub(1)) as usize;
    let chars: Vec<char> = line.chars().collect();
    // column 是 Monaco 约定的 UTF-16 偏移，先换算成字符下标再取词。
    // 光标在行尾之后时 index 停在 chars.len()，下面的回退逻辑再决定取前面哪个词。
    let mut index = chars.len();
    let mut utf16 = 0usize;
    for (i, ch) in chars.iter().enumerate() {
        if utf16 >= target {
            index = i;
            break;
        }
        utf16 += ch.len_utf16();
    }
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    let mut start = index;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    if start == end && index > 0 && is_word(chars[index - 1]) {
        start = index - 1;
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        end = index;
    }
    chars[start..end].iter().collect()
}

fn normalize_rel(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn resolve_base(state: &IndexState, base: &str) -> Option<String> {
    let mut candidates = vec![base.to_string()];
    for ext in ["ts", "tsx", "js", "jsx", "mjs", "cjs", "vue", "svelte", "py", "java", "kt"] {
        candidates.push(format!("{base}.{ext}"));
    }
    for index in ["index.ts", "index.tsx", "index.js", "index.vue"] {
        candidates.push(format!("{base}/{index}"));
    }
    candidates.into_iter().find(|candidate| state.files.contains_key(candidate))
}

/// tsconfig `paths`：前缀最长的模式优先。
fn alias_target(state: &IndexState, from: &str) -> Option<String> {
    state
        .aliases
        .iter()
        .filter_map(|(pattern, target)| match pattern.split_once('*') {
            Some((head, tail)) => {
                let star = from.strip_prefix(head)?.strip_suffix(tail)?;
                Some((head.len(), target.replacen('*', star, 1)))
            }
            None => (pattern == from).then(|| (usize::MAX, target.clone())),
        })
        .max_by_key(|(head, _)| *head)
        .map(|(_, target)| target)
}

fn import_target(state: &IndexState, file: &str, from: &str) -> Option<String> {
    let clean = from.split(['?', '#']).next().unwrap_or(from);
    if clean.starts_with('.') {
        let base = normalize_rel(&format!(
            "{}/{}",
            Path::new(file).parent().map(|p| p.to_string_lossy()).unwrap_or_default(),
            clean
        ));
        return resolve_base(state, &base);
    }
    if let Some(base) = alias_target(state, clean) {
        return resolve_base(state, &base);
    }
    let slash = clean.replace('.', "/");
    // 这些后缀是固定的，先算好再扫：每次跳转扫全表，但不应为每一行都分配一次字符串。
    let suffix = format!("/{clean}");
    let py = format!("/{clean}.py");
    let slash_py = format!("/{slash}.py");
    let init_py = format!("/{slash}/__init__.py");
    let java = format!("/{slash}.java");
    let kotlin = format!("/{slash}.kt");
    for candidate in state.files.keys() {
        if candidate == clean
            || candidate.ends_with(&suffix)
            || candidate.ends_with(&py)
            || candidate.ends_with(&slash_py)
            || candidate.ends_with(&init_py)
            || candidate.ends_with(&java)
            || candidate.ends_with(&kotlin)
        {
            return Some(candidate.clone());
        }
    }
    None
}

fn wanted_name<'a>(import: &'a types::ParsedImport, word: &'a str) -> &'a str {
    if import.alias.as_deref() == Some(word) {
        import.name.as_str()
    } else {
        word
    }
}

/// 这个名字是本文件的一条导入。找不到目标时返回空，不再拿同名符号顶上。
fn resolve_import(state: &IndexState, req: &DefinitionRequest, word: &str) -> Option<Vec<SymbolLocation>> {
    let record = state.files.get(&req.file)?;
    let import = record
        .parsed
        .imports
        .iter()
        .find(|item| item.name != "*" && (item.name == word || item.alias.as_deref() == Some(word)))?;
    let wanted = wanted_name(import, word);
    let mut from = import.from.clone();
    if import.is_static && from.contains('.') {
        from = from.rsplit_once('.').map(|(head, _)| head.to_string()).unwrap_or(from);
    }
    let Some(target) = import_target(state, &record.path, &from) else {
        return Some(named_binding(state, wanted));
    };
    if import.is_namespace {
        return Some(vec![file_location(&target)]);
    }
    let Some(target_record) = state.files.get(&target) else {
        return Some(vec![file_location(&target)]);
    };
    if let Some(symbol) = target_record.symbols.iter().find(|symbol| symbol.name == wanted) {
        return Some(vec![location(symbol)]);
    }
    Some(vec![file_location(&target)])
}

fn query_word(req: &DefinitionRequest) -> String {
    if req.word.trim().is_empty() {
        extract_word(&req.line_text, req.column)
    } else {
        req.word
            .chars()
            .filter(|ch| ch.is_alphanumeric() || *ch == '_' || *ch == '$')
            .collect()
    }
}

fn clean_type_token(token: &str) -> Option<String> {
    let token = token.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$');
    let head = token.split('<').next().unwrap_or(token).trim();
    if head.chars().next()?.is_uppercase() {
        Some(head.to_string())
    } else {
        None
    }
}

/// 从字段签名里取出类型：`private UserService user` 或 `user: UserService`。
fn type_from_signature(signature: &str, name: &str) -> Option<String> {
    let property = format!("{name}:");
    if let Some(pos) = signature.find(&property) {
        let after = signature[pos + property.len()..].trim_start();
        let token = after.split_whitespace().next().unwrap_or(after);
        if let Some(ty) = clean_type_token(token) {
            return Some(ty);
        }
    }
    let tokens: Vec<&str> = signature.split_whitespace().collect();
    let index = tokens.iter().rposition(|token| {
        token.trim_matches(|ch: char| matches!(ch, ';' | ',' | ')' | '{')) == name
    })?;
    if index == 0 {
        return None;
    }
    clean_type_token(tokens[index - 1])
}

fn enclosing_type_name(record: &FileRecord, line: u32) -> Option<String> {
    record
        .symbols
        .iter()
        .filter(|symbol| is_type_kind(symbol.kind) && symbol.line <= line && symbol.end_line >= line)
        .min_by_key(|symbol| symbol.end_line.saturating_sub(symbol.line))
        .map(|symbol| symbol.name.clone())
}

fn receiver_type(state: &IndexState, req: &DefinitionRequest) -> Option<String> {
    let receiver = req.receiver.as_ref()?;
    let record = state.files.get(&req.file)?;
    if matches!(receiver.as_str(), "this" | "self" | "super" | "cls") {
        return enclosing_type_name(record, req.line);
    }
    if receiver.chars().next().is_some_and(|ch| ch.is_uppercase()) {
        return Some(receiver.clone());
    }
    let field = record.symbols.iter().find(|symbol| {
        symbol.name == *receiver
            && matches!(symbol.kind, "field" | "property" | "variable" | "constant")
    })?;
    type_from_signature(&field.signature, receiver)
}

fn looks_like_mapper(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("mapper") || lower.contains("dao") || lower.contains("repository")
}

fn by_line(locations: &mut [SymbolLocation]) {
    locations.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)).then(a.column.cmp(&b.column)));
}

fn star_packages(record: &FileRecord) -> Vec<&str> {
    record
        .parsed
        .imports
        .iter()
        .filter_map(|import| {
            if import.name == "*" || import.from.ends_with(".*") {
                import.from.strip_suffix(".*").filter(|package| !package.is_empty())
            } else {
                None
            }
        })
        .collect()
}

fn bare_name(symbol: &SymbolInfo) -> bool {
    is_type_kind(symbol.kind)
        || (symbol.container.is_none()
            && matches!(
                symbol.kind,
                "function" | "procedure" | "constant" | "variable" | "method"
            ))
}

/// 同一文件、同一容器里的重载算同一个绑定。不同文件的同名符号不算。
fn single_binding(symbols: &[&SymbolInfo]) -> bool {
    if symbols.len() <= 1 {
        return !symbols.is_empty();
    }
    let file = &symbols[0].file;
    let container = &symbols[0].container;
    symbols
        .iter()
        .all(|symbol| &symbol.file == file && &symbol.container == container)
}

fn locations_of(symbols: &[&SymbolInfo]) -> Vec<SymbolLocation> {
    let mut chosen: Vec<SymbolLocation> = symbols.iter().copied().map(location).collect();
    by_line(&mut chosen);
    chosen.truncate(6);
    chosen
}

fn named_binding(state: &IndexState, word: &str) -> Vec<SymbolLocation> {
    let Some(symbols) = state.by_name.get(word) else {
        return Vec::new();
    };
    let visible: Vec<&SymbolInfo> = symbols
        .iter()
        .map(|symbol| symbol.as_ref())
        .filter(|symbol| bare_name(symbol))
        .collect();
    if single_binding(&visible) {
        locations_of(&visible)
    } else {
        Vec::new()
    }
}

fn type_symbols<'a>(state: &'a IndexState, type_name: &str) -> Vec<&'a SymbolInfo> {
    state
        .by_name
        .get(type_name)
        .map(|symbols| {
            symbols
                .iter()
                .map(|symbol| symbol.as_ref())
                .filter(|symbol| is_type_kind(symbol.kind))
                .collect()
        })
        .unwrap_or_default()
}

/// 裸类型名能看见哪一个声明：显式导入、同包、星号导入，最后才是全工作区唯一的那一个。
fn visible_types<'a>(state: &'a IndexState, type_name: &str, from_file: &str) -> Vec<&'a SymbolInfo> {
    let Some(record) = state.files.get(from_file) else {
        let all = type_symbols(state, type_name);
        return if all.len() == 1 { all } else { Vec::new() };
    };
    if let Some(import) = record.parsed.imports.iter().find(|item| {
        item.name != "*" && (item.name == type_name || item.alias.as_deref() == Some(type_name))
    }) {
        let wanted = wanted_name(import, type_name);
        if let Some(target) = import_target(state, &record.path, &import.from) {
            if let Some(symbols) = state.by_name.get(wanted) {
                let imported: Vec<&SymbolInfo> = symbols
                    .iter()
                    .map(|symbol| symbol.as_ref())
                    .filter(|symbol| symbol.file.as_ref() == target && is_type_kind(symbol.kind))
                    .collect();
                if !imported.is_empty() {
                    return imported;
                }
            }
        }
        return Vec::new();
    }
    let all = type_symbols(state, type_name);
    if all.is_empty() {
        return Vec::new();
    }
    if let Some(package) = record.parsed.package_name.as_deref() {
        let same: Vec<&SymbolInfo> = all
            .iter()
            .copied()
            .filter(|symbol| symbol.package_name.as_deref() == Some(package))
            .collect();
        if same.len() == 1 {
            return same;
        }
        if same.len() > 1 {
            return Vec::new();
        }
    }
    let stars = star_packages(record);
    let starred: Vec<&SymbolInfo> = all
        .iter()
        .copied()
        .filter(|symbol| {
            symbol
                .package_name
                .as_deref()
                .is_some_and(|package| stars.contains(&package))
        })
        .collect();
    if starred.len() == 1 {
        return starred;
    }
    if starred.len() > 1 {
        return Vec::new();
    }
    if all.len() == 1 {
        return all;
    }
    Vec::new()
}

fn visible_values<'a>(state: &'a IndexState, word: &str, from_file: &str) -> Vec<&'a SymbolInfo> {
    let Some(symbols) = state.by_name.get(word) else {
        return Vec::new();
    };
    let values: Vec<&SymbolInfo> = symbols
        .iter()
        .map(|symbol| symbol.as_ref())
        .filter(|symbol| {
            symbol.container.is_none()
                && matches!(symbol.kind, "function" | "procedure" | "constant" | "variable")
        })
        .collect();
    if values.is_empty() {
        return Vec::new();
    }
    let narrowed = if let Some(package) = state
        .files
        .get(from_file)
        .and_then(|record| record.parsed.package_name.as_deref())
    {
        let same: Vec<&SymbolInfo> = values
            .iter()
            .copied()
            .filter(|symbol| symbol.package_name.as_deref() == Some(package))
            .collect();
        if !same.is_empty() {
            same
        } else if values.len() == 1 {
            values
        } else {
            return Vec::new();
        }
    } else {
        values
    };
    if single_binding(&narrowed) {
        narrowed
    } else {
        Vec::new()
    }
}

fn member_locations(
    state: &IndexState,
    type_name: &str,
    word: &str,
    from_file: &str,
) -> Vec<SymbolLocation> {
    let types = visible_types(state, type_name, from_file);
    if types.is_empty() {
        return Vec::new();
    }
    let Some(symbols) = state.by_name.get(word) else {
        return Vec::new();
    };
    let hits: Vec<&SymbolInfo> = symbols
        .iter()
        .map(|symbol| symbol.as_ref())
        .filter(|symbol| {
            types.iter().any(|owner| {
                container_named(symbol.container.as_deref(), &owner.name) && owner.file == symbol.file
            })
        })
        .collect();
    if single_binding(&hits) {
        locations_of(&hits)
    } else {
        Vec::new()
    }
}

fn statement_locations(state: &IndexState, word: &str, receiver: &str) -> Vec<SymbolLocation> {
    if !looks_like_mapper(receiver) {
        return Vec::new();
    }
    let Some(symbols) = state.by_name.get(word) else {
        return Vec::new();
    };
    let mut hits: Vec<&SymbolInfo> = symbols
        .iter()
        .map(|symbol| symbol.as_ref())
        .filter(|symbol| symbol.kind == "statement")
        .collect();
    if hits.is_empty() {
        return Vec::new();
    }
    let receiver_lower = receiver.to_lowercase();
    let named: Vec<&SymbolInfo> = hits
        .iter()
        .copied()
        .filter(|symbol| {
            let stem = base_name(&symbol.file);
            !stem.is_empty() && (receiver_lower.contains(&stem) || stem.contains(&receiver_lower))
        })
        .collect();
    if !named.is_empty() {
        hits = named;
    }
    let mut chosen: Vec<SymbolLocation> = hits.into_iter().map(location).collect();
    by_line(&mut chosen);
    chosen.truncate(6);
    chosen
}

fn enclosing_type_names(record: &FileRecord, line: u32) -> Vec<String> {
    let mut types: Vec<&SymbolInfo> = record
        .symbols
        .iter()
        .map(|symbol| symbol.as_ref())
        .filter(|symbol| is_type_kind(symbol.kind) && symbol.line <= line && symbol.end_line >= line)
        .collect();
    types.sort_by_key(|symbol| symbol.end_line.saturating_sub(symbol.line));
    types.into_iter().map(|symbol| symbol.name.clone()).collect()
}

fn declaration_at(record: &FileRecord, word: &str, line: u32, column: u32) -> Option<SymbolLocation> {
    let symbol = record.symbols.iter().find(|symbol| {
        symbol.name == word
            && symbol.line == line
            && column >= symbol.column
            && column <= symbol.column + symbol.name.encode_utf16().count() as u32
    })?;
    Some(location(symbol))
}

/// 当前类的成员，以及本文件顶层的声明。别的类里的同名方法不在作用域里。
fn in_scope_locations(record: &FileRecord, word: &str, line: u32) -> Vec<SymbolLocation> {
    for type_name in enclosing_type_names(record, line) {
        let members: Vec<&SymbolInfo> = record
            .symbols
            .iter()
            .map(|symbol| symbol.as_ref())
            .filter(|symbol| symbol.name == word && container_named(symbol.container.as_deref(), &type_name))
            .collect();
        if !members.is_empty() {
            let mut chosen: Vec<SymbolLocation> = members
                .iter()
                .map(|symbol| location(symbol))
                .collect();
            by_line(&mut chosen);
            chosen.truncate(6);
            return chosen;
        }
    }
    let file_level: Vec<&SymbolInfo> = record
        .symbols
        .iter()
        .map(|symbol| symbol.as_ref())
        .filter(|symbol| symbol.name == word && symbol.container.is_none())
        .collect();
    if file_level.is_empty() {
        return Vec::new();
    }
    let kind = file_level[0].kind;
    if file_level.len() == 1 || file_level.iter().all(|symbol| symbol.kind == kind) {
        let mut chosen: Vec<SymbolLocation> = file_level
            .iter()
            .map(|symbol| location(symbol))
            .collect();
        by_line(&mut chosen);
        chosen.truncate(6);
        return chosen;
    }
    Vec::new()
}

/// 索引里没有这个符号时，才用唯一的同名文件兜底。
fn filename_fallback(state: &IndexState, word: &str) -> Vec<SymbolLocation> {
    if word.chars().count() < 3 {
        return Vec::new();
    }
    let Some(files) = state.by_base.get(&word.to_lowercase()) else {
        return Vec::new();
    };
    if files.len() != 1 {
        return Vec::new();
    }
    vec![file_location(&files[0])]
}

pub fn definition(state: &IndexState, req: &DefinitionRequest) -> Vec<SymbolLocation> {
    let word = query_word(req);
    if word.is_empty() {
        return Vec::new();
    }
    if let Some(record) = state.files.get(&req.file) {
        if let Some(declared) = declaration_at(record, &word, req.line, req.column) {
            return vec![declared];
        }
    }
    // 导入绑定确定后就停。对不上文件时不能改去跳另一个同名符号。
    if let Some(imported) = resolve_import(state, req, &word) {
        return imported;
    }
    if let Some(type_name) = receiver_type(state, req) {
        let members = member_locations(state, &type_name, &word, &req.file);
        if !members.is_empty() {
            return members;
        }
    }
    if let Some(receiver) = &req.receiver {
        let statements = statement_locations(state, &word, receiver);
        if !statements.is_empty() {
            return statements;
        }
    }
    if let Some(record) = state.files.get(&req.file) {
        let local = in_scope_locations(record, &word, req.line);
        if !local.is_empty() {
            return local;
        }
    }
    let types = visible_types(state, &word, &req.file);
    let values = visible_values(state, &word, &req.file);
    if !types.is_empty() && values.is_empty() {
        return locations_of(&types);
    }
    if types.is_empty() && !values.is_empty() {
        return locations_of(&values);
    }
    if !state.by_name.contains_key(&word) {
        return filename_fallback(state, &word);
    }
    Vec::new()
}

fn is_callable(kind: &str) -> bool {
    matches!(kind, "method" | "function" | "constructor" | "procedure")
}

fn type_named<'a>(state: &'a IndexState, file: &str, name: &str) -> Option<&'a SymbolInfo> {
    if let Some(local) = state.by_name.get(name).and_then(|symbols| {
        symbols
            .iter()
            .find(|symbol| symbol.file.as_ref() == file && is_type_kind(symbol.kind))
    }) {
        return Some(local);
    }
    visible_types(state, name, file).into_iter().next()
}

fn link_location(link: &SubtypeLink) -> SymbolLocation {
    SymbolLocation {
        file: link.file.clone(),
        line: link.line,
        column: link.column,
        end_line: link.line,
        end_column: link.column + link.name.encode_utf16().count() as u32,
        preview: link.name.clone(),
        kind: link.kind.clone(),
        container: None,
        signature: Some(link.name.clone()),
    }
}

pub fn type_hierarchy(state: &IndexState, req: &DefinitionRequest) -> TypeHierarchy {
    let word = query_word(req);
    let origin = type_named(state, &req.file, &word).or_else(|| {
        definition(state, req)
            .into_iter()
            .find(|item| is_type_kind(&item.kind))
            .and_then(|item| type_named(state, &item.file, &word))
    });
    let Some(origin) = origin else {
        return TypeHierarchy {
            name: word,
            supers: Vec::new(),
            subs: Vec::new(),
        };
    };
    let mut supers = Vec::new();
    let mut seen = HashSet::new();
    seen.insert(origin.name.clone());
    let mut queue = vec![(origin.file.clone(), origin.name.clone())];
    let mut index = 0;
    while index < queue.len() && supers.len() < 24 {
        let (file, name) = queue[index].clone();
        index += 1;
        let Some(record) = state.files.get(file.as_ref()) else {
            continue;
        };
        let Some((_, parents)) = record.parsed.relations.iter().find(|(item, _)| item == &name) else {
            continue;
        };
        for parent in parents {
            if !seen.insert(parent.clone()) {
                continue;
            }
            let Some(symbol) = type_named(state, &file, parent) else {
                continue;
            };
            supers.push(location(symbol));
            queue.push((symbol.file.clone(), symbol.name.clone()));
        }
    }
    let package = state
        .files
        .get(origin.file.as_ref())
        .and_then(|record| record.parsed.package_name.clone());
    let mut subs: Vec<SymbolLocation> = state
        .subtypes
        .get(&origin.name)
        .map(|list| {
            let same: Vec<&SubtypeLink> = list
                .iter()
                .filter(|link| {
                    package.as_ref().is_some_and(|pkg| {
                        state
                            .files
                            .get(&link.file)
                            .and_then(|record| record.parsed.package_name.as_ref())
                            == Some(pkg)
                    })
                })
                .collect();
            let chosen: Vec<&SubtypeLink> = if same.is_empty() { list.iter().collect() } else { same };
            chosen.into_iter().take(40).map(link_location).collect()
        })
        .unwrap_or_default();
    by_line(&mut subs);
    TypeHierarchy {
        name: origin.name.clone(),
        supers,
        subs,
    }
}

fn enclosing_callable(record: &FileRecord, line: u32) -> Option<&SymbolInfo> {
    record
        .symbols
        .iter()
        .map(|symbol| symbol.as_ref())
        .filter(|symbol| is_callable(symbol.kind) && symbol.line <= line && symbol.end_line >= line)
        .min_by_key(|symbol| symbol.end_line.saturating_sub(symbol.line))
}

pub struct CallFocus {
    pub file: String,
    pub name: String,
    pub line: u32,
    pub end_line: u32,
}

pub fn call_focus(state: &IndexState, req: &DefinitionRequest) -> Option<CallFocus> {
    let word = query_word(req);
    let located = definition(state, req);
    if let Some(item) = located.iter().find(|item| is_callable(&item.kind)) {
        if let Some(record) = state.files.get(&item.file) {
            if let Some(symbol) = record.symbols.iter().find(|symbol| {
                symbol.name == word && symbol.line == item.line && is_callable(symbol.kind)
            }) {
                return Some(CallFocus {
                    file: item.file.clone(),
                    name: symbol.name.clone(),
                    line: symbol.line,
                    end_line: symbol.end_line,
                });
            }
        }
    }
    let record = state.files.get(&req.file)?;
    let symbol = enclosing_callable(record, req.line)?;
    Some(CallFocus {
        file: req.file.clone(),
        name: symbol.name.clone(),
        line: symbol.line,
        end_line: symbol.end_line,
    })
}

/// 方法体里的调用。`user.save(` 会带上接收者，光写 `save(` 则没有。
pub fn call_sites(text: &str) -> Vec<(Option<String>, String)> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() && found.len() < 40 {
        if chars[index] == '/' && chars.get(index + 1) == Some(&'/') {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
            continue;
        }
        if chars[index] == '"' || chars[index] == '\'' || chars[index] == '`' {
            let quote = chars[index];
            index += 1;
            while index < chars.len() && chars[index] != quote && chars[index] != '\n' {
                if chars[index] == '\\' {
                    index += 1;
                }
                index += 1;
            }
            index += 1;
            continue;
        }
        let word_char = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
        if !word_char(chars[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && word_char(chars[index]) {
            index += 1;
        }
        let mut cursor = index;
        while cursor < chars.len() && chars[cursor].is_whitespace() {
            cursor += 1;
        }
        if chars.get(cursor) != Some(&'(') {
            continue;
        }
        let name: String = chars[start..index].iter().collect();
        if is_call_keyword(&name) {
            continue;
        }
        let mut receiver = None;
        if start > 0 && chars[start - 1] == '.' {
            let mut end = start - 1;
            while end > 0 && chars[end - 1].is_whitespace() {
                end -= 1;
            }
            let mut begin = end;
            while begin > 0 && word_char(chars[begin - 1]) {
                begin -= 1;
            }
            if begin < end {
                receiver = Some(chars[begin..end].iter().collect());
            }
        }
        if seen.insert((receiver.clone(), name.clone())) {
            found.push((receiver, name));
        }
    }
    found
}

fn is_call_keyword(name: &str) -> bool {
    matches!(
        name,
        "if" | "for" | "while"
            | "switch"
            | "catch"
            | "return"
            | "new"
            | "throw"
            | "else"
            | "do"
            | "sizeof"
            | "typeof"
            | "match"
            | "loop"
            | "when"
    )
}

pub fn answer_call(state: &IndexState, req: &DefinitionRequest, body: &str) -> CallHierarchy {
    let Some(focus) = call_focus(state, req) else {
        return CallHierarchy {
            name: query_word(req),
            callers: Vec::new(),
            callees: Vec::new(),
        };
    };
    let matches: Vec<SearchMatch> = state
        .callers
        .get(&focus.name)
        .map(|list| {
            list.iter()
                .map(|item| SearchMatch {
                    file: item.file.to_string(),
                    line: item.line,
                    column: 1,
                    end_column: 1,
                    text: String::new(),
                    text_offset: 0,
                    match_text: focus.name.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    finish_calls(state, &focus, &matches, &call_sites(body))
}

pub fn finish_calls(
    state: &IndexState,
    focus: &CallFocus,
    matches: &[SearchMatch],
    sites: &[(Option<String>, String)],
) -> CallHierarchy {
    let mut callers = Vec::new();
    let mut seen = HashSet::new();
    for item in matches {
        let Some(record) = state.files.get(&item.file) else {
            continue;
        };
        let Some(symbol) = enclosing_callable(record, item.line) else {
            continue;
        };
        if symbol.line == focus.line && item.file == focus.file && symbol.name == focus.name {
            continue;
        }
        // 调用表按「名字(」收录，同名方法的声明行也在里面，那是声明，不是调用。
        if symbol.name == focus.name && symbol.line == item.line {
            continue;
        }
        let key = format!("{}:{}:{}", item.file, symbol.line, symbol.name);
        if !seen.insert(key) {
            continue;
        }
        callers.push(location(symbol));
        if callers.len() >= 60 {
            break;
        }
    }
    let mut callees = Vec::new();
    let mut seen_callees = HashSet::new();
    for (receiver, name) in sites {
        let request = DefinitionRequest {
            file: focus.file.clone(),
            line: focus.line.saturating_add(1).min(focus.end_line),
            column: 1,
            word: name.clone(),
            line_text: String::new(),
            receiver: receiver.clone(),
        };
        for item in definition(state, &request) {
            if !is_callable(&item.kind) {
                continue;
            }
            // 方法体从声明行开始截取，声明里的方法名会解析回方法自己，不是它调用了自己。
            if item.file == focus.file && item.line == focus.line {
                continue;
            }
            let key = format!("{}:{}:{}", item.file, item.line, name);
            if seen_callees.insert(key) {
                callees.push(item);
            }
            if callees.len() >= 40 {
                break;
            }
        }
    }
    by_line(&mut callers);
    by_line(&mut callees);
    CallHierarchy {
        name: focus.name.clone(),
        callers,
        callees,
    }
}

fn word_bounds(line: &str, column: u32) -> (u32, u32) {
    if line.is_empty() {
        return (column.max(1), column.max(1));
    }
    let chars: Vec<char> = line.chars().collect();
    let mut utf16_at = vec![0usize; chars.len() + 1];
    let mut acc = 0usize;
    for (index, ch) in chars.iter().enumerate() {
        utf16_at[index] = acc;
        acc += ch.len_utf16();
    }
    utf16_at[chars.len()] = acc;
    let target = column.saturating_sub(1) as usize;
    let mut index = chars.len().saturating_sub(1);
    for (i, &offset) in utf16_at.iter().take(chars.len()).enumerate() {
        if offset >= target {
            index = i;
            break;
        }
        index = i;
    }
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    if chars.get(index).is_some_and(|ch| !is_word(*ch)) && index > 0 && is_word(chars[index - 1]) {
        index -= 1;
    }
    let mut start = index;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    if start >= end {
        return (column.max(1), column.max(1));
    }
    (utf16_at[start] as u32 + 1, utf16_at[end] as u32 + 1)
}

pub fn hover(state: &IndexState, req: &DefinitionRequest) -> Option<HoverResult> {
    let word = query_word(req);
    if word.is_empty() {
        return None;
    }
    let locations = definition(state, req);
    let first = locations.first()?;
    let record = state.files.get(&first.file)?;
    let parsed = record
        .symbols
        .iter()
        .map(|symbol| symbol.as_ref())
        .find(|symbol| symbol.line == first.line && symbol.column == first.column);
    let kind = parsed.map(|symbol| symbol.kind).unwrap_or(first.kind.as_str());
    let container = parsed
        .and_then(|symbol| symbol.container.as_deref())
        .map(str::to_string)
        .or_else(|| first.container.clone());
    let signature = parsed
        .map(|symbol| symbol.signature.to_string())
        .or_else(|| first.signature.clone())
        .unwrap_or_else(|| first.preview.clone());
    let doc = parsed.and_then(|symbol| symbol.doc.as_deref()).map(str::to_string);
    let mut body = vec![format!(
        "**{kind}**{}",
        container
            .as_ref()
            .map(|value| format!(" in `{value}`"))
            .unwrap_or_default()
    )];
    body.push(format!("```{}\n{}\n```", record.parsed.language, signature));
    if let Some(doc) = doc {
        body.push(doc);
    }
    body.push(format!("`{}:{}`", first.file, first.line));
    let (start_column, end_column) = if req.line_text.is_empty() {
        (req.column.max(1), req.column.max(1) + word.encode_utf16().count() as u32)
    } else {
        word_bounds(&req.line_text, req.column)
    };
    Some(HoverResult {
        contents: vec![body.join("\n\n")],
        range: Some(HoverRange {
            start_line: req.line,
            start_column,
            end_line: req.line,
            end_column,
        }),
    })
}

pub fn document_symbols(state: &IndexState, file: &str) -> Vec<SymbolInfo> {
    state
        .files
        .get(file)
        .map(|record| {
            record
                .symbols
                .iter()
                .map(|symbol| (**symbol).clone())
                .collect()
        })
        .unwrap_or_default()
}

/// query 需预先小写化；target 流式扫描，不做任何堆分配。
fn fuzzy_score(query: &[char], target: impl Iterator<Item = char>) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let mut score = 0i32;
    let mut qi = 0usize;
    let mut previous: Option<usize> = None;
    let mut prev_char: Option<char> = None;
    for (index, ch) in target.enumerate() {
        let lowered = if ch.is_ascii() {
            ch.to_ascii_lowercase()
        } else {
            ch.to_lowercase().next().unwrap_or(ch)
        };
        if lowered != query[qi] {
            prev_char = Some(ch);
            continue;
        }
        let mut char_score = 12;
        if index == 0 {
            char_score += 18;
        } else if let Some(prev) = prev_char {
            if matches!(prev, '/' | '\\' | '.' | '-' | '_' | ' ' | ':' | '@') {
                char_score += 16;
            } else if ch.is_uppercase() && prev.is_lowercase() {
                char_score += 12;
            }
        }
        if previous == Some(index.wrapping_sub(1)) {
            char_score += 10;
        }
        score += char_score;
        previous = Some(index);
        prev_char = Some(ch);
        qi += 1;
        if qi == query.len() {
            return Some(score);
        }
    }
    None
}

pub fn workspace_symbols(state: &IndexState, query: &str, limit: usize) -> Vec<SymbolInfo> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let query: Vec<char> = query.to_lowercase().chars().collect();
    let limit = limit.min(200);
    let score_of = |symbol: &SymbolInfo| {
        // 等价于对 "名字 容器 文件" 拼接串打分，但不必为每个符号常驻一份拼接串。
        let key = symbol
            .name
            .chars()
            .chain(std::iter::once(' '))
            .chain(symbol.container.as_deref().unwrap_or("").chars())
            .chain(std::iter::once(' '))
            .chain(symbol.file.chars());
        fuzzy_score(&query, key)
    };
    let better = |a: &(i32, usize), b: &(i32, usize)| b.0.cmp(&a.0).then(a.1.cmp(&b.1));
    const CHUNK: usize = 4096;
    // 每块只留自己的前 limit 名：短查询会命中几乎所有符号，全量收集再排序会按符号总数放大。
    let top_of_chunk = |(chunk_index, chunk): (usize, &[Arc<SymbolInfo>])| {
        let mut local: Vec<(i32, usize)> = chunk
            .iter()
            .enumerate()
            .filter_map(|(offset, symbol)| {
                score_of(symbol).map(|score| (score, chunk_index * CHUNK + offset))
            })
            .collect();
        local.sort_by(better);
        local.truncate(limit);
        local
    };
    // 符号表有几十万项时单线程要扫上百毫秒，期间还占着索引锁；按块并行后各核分摊。
    let mut ranked: Vec<(i32, usize)> = if state.all.len() >= 20_000 {
        state
            .all
            .par_chunks(CHUNK)
            .enumerate()
            .flat_map_iter(top_of_chunk)
            .collect()
    } else {
        state.all.chunks(CHUNK).enumerate().flat_map(top_of_chunk).collect()
    };
    ranked.sort_by(better);
    ranked.truncate(limit);
    ranked
        .into_iter()
        .map(|(_, index)| (*state.all[index]).clone())
        .collect()
}

pub struct ReferencePlan {
    pub root: PathBuf,
    pub files: Option<Arc<Vec<String>>>,
    pub word: String,
    decl_file: Option<String>,
    kind: String,
    unique: bool,
    related: HashSet<String>,
    same_package: HashSet<String>,
}

/// 在索引锁内只做内存筛选，真正扫文件放到锁外。
pub fn plan_references(state: &IndexState, req: &DefinitionRequest) -> Option<ReferencePlan> {
    let root = state.root.clone()?;
    let word = query_word(req);
    if word.is_empty() {
        return None;
    }
    let defs = definition(state, req);
    let best = defs.first();
    let decl_file = best.map(|item| item.file.clone());
    let kind = best.map(|item| item.kind.clone()).unwrap_or_default();
    let unique = state.by_name.get(&word).is_some_and(|symbols| symbols.len() == 1);
    let mut related = HashSet::new();
    for (path, record) in &state.files {
        if record.parsed.imports.iter().any(|item| {
            item.name == word || item.alias.as_deref() == Some(word.as_str())
        }) {
            related.insert(path.clone());
        }
    }
    let mut same_package = HashSet::new();
    if let Some(decl) = &decl_file {
        if let Some(package) = state.files.get(decl).and_then(|record| record.parsed.package_name.clone()) {
            for (path, record) in &state.files {
                if record.parsed.package_name.as_ref() == Some(&package) {
                    same_package.insert(path.clone());
                }
            }
        }
    }
    Some(ReferencePlan {
        root,
        files: if state.files_ready {
            Some(Arc::clone(&state.all_files))
        } else {
            None
        },
        word,
        decl_file,
        kind,
        unique,
        related,
        same_package,
    })
}

fn comment_only(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("//")
        || trimmed.starts_with('#')
        || trimmed.starts_with('*')
        || trimmed.starts_with("/*")
}

fn keep_reference(plan: &ReferencePlan, item: &SearchMatch) -> bool {
    if comment_only(&item.text) {
        return false;
    }
    if plan.decl_file.as_ref() == Some(&item.file) || plan.related.contains(&item.file) {
        return true;
    }
    let member = item.text.contains(&format!(".{}", plan.word))
        || item.text.contains(&format!("::{}", plan.word));
    let call = item.text.contains(&format!("{}(", plan.word));
    let type_kind = is_type_kind(&plan.kind) || plan.kind == "file";
    if plan.same_package.contains(&item.file) {
        return type_kind || member || call;
    }
    !type_kind && member
}

pub fn finish_references(plan: &ReferencePlan, searched: SearchResult) -> ReferenceResult {
    let kept: Vec<SearchMatch> = if plan.unique || plan.decl_file.is_none() {
        searched
            .matches
            .into_iter()
            .filter(|item| !comment_only(&item.text))
            .collect()
    } else {
        searched
            .matches
            .into_iter()
            .filter(|item| keep_reference(plan, item))
            .collect()
    };
    let truncated = searched.truncated || kept.len() > 1000;
    ReferenceResult {
        word: plan.word.clone(),
        truncated,
        matches: kept.into_iter().take(1000).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(value: &str) -> Vec<char> {
        value.to_lowercase().chars().collect()
    }

    #[test]
    fn fuzzy_score_bonuses() {
        assert_eq!(fuzzy_score(&q("foo"), "foo".chars()), Some(74));
        assert_eq!(fuzzy_score(&q("foo"), "FOO".chars()), Some(74));
        assert_eq!(fuzzy_score(&q("fb"), "fooBar".chars()), Some(54));
        assert_eq!(fuzzy_score(&q("fb"), "fBar".chars()), Some(64));
        assert_eq!(fuzzy_score(&q("sb"), "src/bar".chars()), Some(58));
        assert_eq!(fuzzy_score(&q(""), "anything".chars()), Some(0));
        assert_eq!(fuzzy_score(&q("xyz"), "foo".chars()), None);
        assert_eq!(fuzzy_score(&q("fo"), "oof".chars()), None);
    }

    #[test]
    fn extract_word_uses_utf16_columns() {
        assert_eq!(extract_word("hello world", 1), "hello");
        assert_eq!(extract_word("hello world", 7), "world");
        assert_eq!(extract_word("hello world", 6), "hello");
        assert_eq!(extract_word("hello world", 12), "world");
        assert_eq!(extract_word("hello ", 7), "");
        assert_eq!(extract_word("hello ", 6), "hello");
        assert_eq!(extract_word("hello", 6), "hello");
        assert_eq!(extract_word("你好 world", 1), "你好");
        assert_eq!(extract_word("你好 world", 4), "world");
        assert_eq!(extract_word("a😀b", 4), "b");
        assert_eq!(extract_word("", 1), "");
    }

    #[test]
    fn maintain_all_files_tracks_changes() {
        let dir = std::env::temp_dir().join(format!("glance-index-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/a.rs"), "fn a() {}").unwrap();
        fs::write(dir.join("src/b.rs"), "fn b() {}").unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            all_files: Arc::new(vec!["src/a.rs".into(), "src/b.rs".into()]),
            files_ready: true,
            ..Default::default()
        };

        fs::write(dir.join("src/c.rs"), "fn c() {}").unwrap();
        maintain_all_files(&mut state, "src/c.rs", &dir.join("src/c.rs"));
        maintain_all_files(&mut state, "src/c.rs", &dir.join("src/c.rs"));
        assert_eq!(*state.all_files, vec!["src/a.rs", "src/b.rs", "src/c.rs"]);

        fs::remove_file(dir.join("src/a.rs")).unwrap();
        maintain_all_files(&mut state, "src/a.rs", &dir.join("src/a.rs"));
        assert_eq!(*state.all_files, vec!["src/b.rs", "src/c.rs"]);

        fs::create_dir_all(dir.join("lib")).unwrap();
        fs::write(dir.join("lib/d.rs"), "fn d() {}").unwrap();
        maintain_all_files(&mut state, "lib", &dir.join("lib"));
        assert_eq!(*state.all_files, vec!["lib/d.rs", "src/b.rs", "src/c.rs"]);

        fs::remove_dir_all(dir.join("src")).unwrap();
        maintain_all_files(&mut state, "src", &dir.join("src"));
        assert_eq!(*state.all_files, vec!["lib/d.rs"]);

        let _ = fs::remove_dir_all(&dir);
    }

    fn temp_workspace(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glance-index-test-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        dir
    }

    fn apply(state: &mut IndexState, root: &Path, paths: &[&str]) {
        let owned: Vec<String> = paths.iter().map(|path| path.to_string()).collect();
        apply_changes(state, root, &owned);
    }

    #[test]
    fn directory_events_reconcile_whole_subtree() {
        let dir = temp_workspace("dir-events");
        fs::create_dir_all(dir.join("src/a/inner")).unwrap();
        fs::write(dir.join("src/a/X.java"), "class X {}").unwrap();
        fs::write(dir.join("src/a/inner/Y.java"), "class Y {}").unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(&mut state, &dir, &["src/a/X.java", "src/a/inner/Y.java"]);
        assert_eq!(state.files.len(), 2);
        assert_consistent(&state);

        // 目录改名只上报目录自身的新旧两个路径，子文件没有事件。
        fs::rename(dir.join("src/a"), dir.join("src/b")).unwrap();
        apply(&mut state, &dir, &["src/a", "src/b"]);
        assert_consistent(&state);
        assert!(state.files.contains_key("src/b/X.java"));
        assert!(state.files.contains_key("src/b/inner/Y.java"));
        assert!(!state.files.contains_key("src/a/X.java"));
        assert_eq!(state.all.len(), 2);
        assert!(state.all.iter().all(|symbol| symbol.file.starts_with("src/b/")));
        assert_eq!(*state.all_files, vec!["src/b/X.java", "src/b/inner/Y.java"]);

        // 新建目录后往里写文件：目录事件先到，同样要补上索引。
        fs::create_dir_all(dir.join("src/c")).unwrap();
        fs::write(dir.join("src/c/Z.java"), "class Z {}").unwrap();
        apply(&mut state, &dir, &["src/c"]);
        assert!(state.files.contains_key("src/c/Z.java"));
        assert_eq!(state.all.len(), 3);
        assert_consistent(&state);

        // 移到废纸篓：旧目录整体消失。
        fs::remove_dir_all(dir.join("src/b")).unwrap();
        apply(&mut state, &dir, &["src/b", "src/b/inner/Y.java"]);
        assert_eq!(state.files.len(), 1);
        assert!(state.all.iter().all(|symbol| symbol.file.as_ref() == "src/c/Z.java"));
        assert_eq!(*state.all_files, vec!["src/c/Z.java"]);
        assert_consistent(&state);

        // git checkout 替换目录：同批里既有目录事件也有子文件事件。
        fs::remove_dir_all(dir.join("src/c")).unwrap();
        fs::create_dir_all(dir.join("src/c")).unwrap();
        fs::write(dir.join("src/c/W.java"), "class W {}").unwrap();
        apply(&mut state, &dir, &["src/c", "src/c", "src/c/W.java", "src/c/Z.java"]);
        assert_eq!(state.files.len(), 1);
        assert!(state.files.contains_key("src/c/W.java"));
        assert_consistent(&state);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refresh_file_keeps_unchanged_record_and_releases_missing() {
        let dir = temp_workspace("file-events");
        let file = dir.join("src/X.java");
        fs::write(&file, "class X {}").unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(&mut state, &dir, &["src/X.java"]);
        let before = state.all[0].clone();

        apply(&mut state, &dir, &["src/X.java"]);
        assert_eq!(state.all.len(), 1);
        assert_eq!(state.all[0].id(), before.id());

        // git checkout 这类"先删后建"会在同一批里同时报旧文件删除和新文件创建。
        fs::remove_file(&file).unwrap();
        fs::write(dir.join("src/X.java"), "class X {\n    void renamed() {\n    }\n}\n").unwrap();
        apply(&mut state, &dir, &["src/X.java", "src/X.java"]);
        let names: Vec<&str> = state.all.iter().map(|symbol| symbol.name.as_str()).collect();
        assert_eq!(names, vec!["X", "renamed"]);

        fs::remove_file(&file).unwrap();
        apply(&mut state, &dir, &["src/X.java"]);
        assert!(state.files.is_empty());
        assert!(state.all.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn alias_and_multiline_imports_resolve() {
        let dir = temp_workspace("alias");
        fs::write(
            dir.join("tsconfig.json"),
            "// 注释与尾随逗号都要容忍\n{\n  \"compilerOptions\": {\n    \"baseUrl\": \".\",\n    \"paths\": { \"@/*\": [\"src/*\", \"unused/*\"], },\n  },\n}\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("src/components/DeployNotify")).unwrap();
        fs::create_dir_all(dir.join("src/utils")).unwrap();
        fs::write(dir.join("src/components/DeployNotify/index.vue"), "<template><div /></template>\n").unwrap();
        fs::write(
            dir.join("src/utils/cost-options.ts"),
            "export function loadCostCenterOptions() {}\nexport function clearAllOptionCaches() {}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/App.vue"),
            "<script>\nimport DeployNotify from '@/components/DeployNotify/index.vue'\nimport {\n  loadCostCenterOptions,\n  clearAllOptionCaches as clearCaches,\n} from \"@/utils/cost-options\";\nexport default {\n  name: 'App',\n}\n</script>\n",
        )
        .unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(&mut state, &dir, &["src/App.vue", "src/components/DeployNotify/index.vue", "src/utils/cost-options.ts"]);
        assert!(definition(&state, &request("src/App.vue", "DeployNotify")).is_empty());
        apply(&mut state, &dir, &["tsconfig.json"]);
        let jump = |word: &str| {
            definition(&state, &request("src/App.vue", word))
                .into_iter()
                .next()
                .map(|location| format!("{}:{}", location.file, location.line))
        };
        assert_eq!(jump("DeployNotify").as_deref(), Some("src/components/DeployNotify/index.vue:1"));
        assert_eq!(jump("loadCostCenterOptions").as_deref(), Some("src/utils/cost-options.ts:1"));
        assert_eq!(jump("clearCaches").as_deref(), Some("src/utils/cost-options.ts:2"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn definition_follows_the_receiver_not_every_same_name() {
        let dir = temp_workspace("receiver");
        fs::write(
            dir.join("src/Job.java"),
            "package app;\n\nclass Job {\n    private UserService user;\n    void run() {\n        user.save();\n        this.run();\n    }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/UserService.java"),
            "package app;\n\nclass UserService {\n    void save() {\n    }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/Other.java"),
            "package other;\n\nclass Other {\n    void save() {\n    }\n}\n",
        )
        .unwrap();
        fs::write(dir.join("src/Save.java"), "package other;\n\nclass Save {\n}\n").unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(
            &mut state,
            &dir,
            &["src/Job.java", "src/UserService.java", "src/Other.java", "src/Save.java"],
        );

        let hits = definition(
            &state,
            &DefinitionRequest {
                file: "src/Job.java".into(),
                line: 6,
                column: 14,
                word: "save".into(),
                line_text: "        user.save();".into(),
                receiver: Some("user".into()),
            },
        );
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].file, "src/UserService.java");
        assert_eq!(hits[0].container.as_deref(), Some("UserService"));
        assert_eq!(hits[0].end_line, hits[0].line);

        let local = definition(
            &state,
            &DefinitionRequest {
                file: "src/Job.java".into(),
                line: 7,
                column: 14,
                word: "run".into(),
                line_text: "        this.run();".into(),
                receiver: Some("this".into()),
            },
        );
        assert_eq!(local.len(), 1, "{local:?}");
        assert_eq!(local[0].file, "src/Job.java");
        assert_eq!(local[0].container.as_deref(), Some("Job"));

        let plan = plan_references(
            &state,
            &DefinitionRequest {
                file: "src/Job.java".into(),
                line: 6,
                column: 14,
                word: "save".into(),
                line_text: "        user.save();".into(),
                receiver: Some("user".into()),
            },
        )
        .unwrap();
        let finished = finish_references(
            &plan,
            crate::types::SearchResult {
                matches: vec![
                    match_at("src/Job.java", "        user.save();"),
                    match_at("src/UserService.java", "    void save() {"),
                    match_at("src/Other.java", "    void save() {"),
                    match_at("src/Note.java", "    // save later"),
                    match_at("src/Far.java", "        account.save();"),
                ],
                file_count: 5,
                truncated: false,
                elapsed_ms: 0,
                error: None,
            },
        );
        let files: Vec<&str> = finished.matches.iter().map(|item| item.file.as_str()).collect();
        assert!(files.contains(&"src/Job.java"), "{files:?}");
        assert!(files.contains(&"src/UserService.java"), "{files:?}");
        assert!(files.contains(&"src/Far.java"), "{files:?}");
        assert!(!files.contains(&"src/Other.java"), "{files:?}");
        assert!(!files.contains(&"src/Note.java"), "{files:?}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hover_keeps_docs_after_the_parsed_copy_is_dropped() {
        let dir = temp_workspace("hover-doc");
        fs::write(
            dir.join("src/A.java"),
            "class A {\n    /** 说明 */\n    void run() {\n    }\n}\n",
        )
        .unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(&mut state, &dir, &["src/A.java"]);
        let result = hover(
            &state,
            &DefinitionRequest {
                file: "src/A.java".into(),
                line: 3,
                column: 10,
                word: "run".into(),
                line_text: "    void run() {".into(),
                receiver: None,
            },
        );
        let _ = fs::remove_dir_all(&dir);

        let contents = result.expect("hover 应该命中方法声明").contents.join("\n");
        assert!(contents.contains("说明"), "{contents}");
    }

    #[test]
    fn cached_files_are_reused_only_when_the_stamp_matches() {
        let dir = temp_workspace("cache-reuse");
        let file = dir.join("src/A.java");
        fs::write(&file, "class A {}").unwrap();
        let metadata = fs::metadata(&file).unwrap();
        let mtime = crate::files::mtime_ms(&metadata);
        let size = metadata.len();
        let parsed = types::ParsedFile {
            language: "java".into(),
            ..Default::default()
        };
        let batch = vec!["src/A.java".to_string(), "src/missing.java".to_string()];

        let mut cached = HashMap::new();
        cached.insert(
            "src/A.java".to_string(),
            cache::CachedFile {
                mtime_ms: mtime,
                size,
                symbols: Vec::new(),
                parsed: parsed.clone(),
            },
        );
        let (reused, pending) = take_cached(&dir, &batch, &mut cached);
        assert_eq!(reused.len(), 1);
        assert_eq!(reused[0].path, "src/A.java");
        assert_eq!(pending, vec!["src/missing.java".to_string()]);

        // 时间戳对不上就重新解析，不能拿旧符号糊弄。
        let mut cached = HashMap::new();
        cached.insert(
            "src/A.java".to_string(),
            cache::CachedFile {
                mtime_ms: mtime - 5000.0,
                size,
                symbols: Vec::new(),
                parsed,
            },
        );
        let (reused, pending) = take_cached(&dir, &batch, &mut cached);
        assert!(reused.is_empty());
        assert_eq!(pending, batch);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn nested_class_members_resolve_inside_their_scope() {
        let dir = temp_workspace("nested");
        fs::write(
            dir.join("src/Outer.java"),
            "package app;\n\nclass Outer {\n    class Inner {\n        void helper() {\n        }\n\n        void run() {\n            helper();\n        }\n    }\n}\n",
        )
        .unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(&mut state, &dir, &["src/Outer.java"]);
        let hits = definition(
            &state,
            &DefinitionRequest {
                file: "src/Outer.java".into(),
                line: 9,
                column: 13,
                word: "helper".into(),
                line_text: "            helper();".into(),
                receiver: None,
            },
        );
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].line, 5);
        assert_eq!(hits[0].container.as_deref(), Some("Outer.Inner"));
    }

    #[test]
    fn definition_uses_the_binding_not_another_symbol_with_the_same_name() {
        let dir = temp_workspace("binding");
        fs::create_dir_all(dir.join("src/app")).unwrap();
        fs::create_dir_all(dir.join("src/other")).unwrap();
        fs::write(
            dir.join("src/app/Job.java"),
            "package app;\n\nclass Job {\n    void run() {\n        save();\n    }\n    void save() {\n    }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/other/Other.java"),
            "package other;\n\nclass Other {\n    void save() {\n    }\n}\n",
        )
        .unwrap();
        fs::write(dir.join("src/app/User.java"), "package app;\n\nclass User {\n}\n").unwrap();
        fs::write(dir.join("src/other/User.java"), "package other;\n\nclass User {\n}\n").unwrap();
        fs::write(
            dir.join("src/Star.java"),
            "package third;\nimport app.*;\n\nclass Star {\n    User user;\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/Ambiguous.java"),
            "package third;\n\nclass Ambiguous {\n    User user;\n}\n",
        )
        .unwrap();
        fs::write(dir.join("src/Only.java"), "package one;\n\nclass OnlyOnce {\n}\n").unwrap();
        fs::write(
            dir.join("src/Use.java"),
            "package two;\n\nclass Use {\n    OnlyOnce value;\n}\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("src/people")).unwrap();
        fs::write(dir.join("src/people/User.kt"), "package people\n\nclass User\n").unwrap();
        fs::write(
            dir.join("src/Main.kt"),
            "package app\nimport people.User as Person\n\nclass Main {\n    Person person\n}\n",
        )
        .unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(
            &mut state,
            &dir,
            &[
                "src/app/Job.java",
                "src/other/Other.java",
                "src/app/User.java",
                "src/other/User.java",
                "src/Star.java",
                "src/Ambiguous.java",
                "src/Only.java",
                "src/Use.java",
                "src/people/User.kt",
                "src/Main.kt",
            ],
        );

        let at = |file: &str, line: u32, column: u32, word: &str, line_text: &str| DefinitionRequest {
            file: file.into(),
            line,
            column,
            word: word.into(),
            line_text: line_text.into(),
            receiver: None,
        };
        let save = definition(&state, &at("src/app/Job.java", 5, 9, "save", "        save();"));
        assert_eq!(save.len(), 1, "{save:?}");
        assert_eq!(save[0].file, "src/app/Job.java");
        assert_eq!(save[0].container.as_deref(), Some("Job"));

        let ambiguous = definition(&state, &at("src/Ambiguous.java", 4, 5, "User", "    User user;"));
        assert!(ambiguous.is_empty(), "{ambiguous:?}");

        let starred = definition(&state, &at("src/Star.java", 5, 5, "User", "    User user;"));
        assert_eq!(starred.len(), 1, "{starred:?}");
        assert_eq!(starred[0].file, "src/app/User.java");

        let only = definition(&state, &at("src/Use.java", 4, 5, "OnlyOnce", "    OnlyOnce value;"));
        assert_eq!(only.len(), 1, "{only:?}");
        assert_eq!(only[0].file, "src/Only.java");

        let alias = definition(&state, &at("src/Main.kt", 5, 5, "Person", "    Person person"));
        assert_eq!(alias.len(), 1, "{alias:?}");
        assert_eq!(alias[0].file, "src/people/User.kt");
        assert_eq!(alias[0].line, 3);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn type_hierarchy_follows_extends_and_call_sites_keep_the_receiver() {
        let dir = temp_workspace("hierarchy");
        fs::write(
            dir.join("src/Base.java"),
            "package app;\n\nclass Base {\n    void save() {\n    }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/Job.java"),
            "package app;\n\nclass Job extends Base {\n    void run() {\n        user.save();\n        helper.load();\n    }\n}\n",
        )
        .unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(&mut state, &dir, &["src/Base.java", "src/Job.java"]);
        let hierarchy = type_hierarchy(
            &state,
            &DefinitionRequest {
                file: "src/Job.java".into(),
                line: 3,
                column: 7,
                word: "Job".into(),
                line_text: "class Job extends Base {".into(),
                receiver: None,
            },
        );
        assert_eq!(hierarchy.supers.len(), 1, "{:?}", hierarchy.supers);
        assert_eq!(hierarchy.supers[0].file, "src/Base.java");
        let subs = type_hierarchy(
            &state,
            &DefinitionRequest {
                file: "src/Base.java".into(),
                line: 3,
                column: 7,
                word: "Base".into(),
                line_text: "class Base {".into(),
                receiver: None,
            },
        );
        assert_eq!(subs.subs.len(), 1, "{:?}", subs.subs);
        assert_eq!(subs.subs[0].file, "src/Job.java");
        let sites = call_sites("        user.save();\n        helper.load();\n        save();\n");
        assert!(sites.iter().any(|(receiver, name)| receiver.as_deref() == Some("user") && name == "save"));
        assert!(sites.iter().any(|(receiver, name)| receiver.is_none() && name == "save"));
        assert!(state
            .callers
            .get("save")
            .is_some_and(|calls| calls.iter().any(|call| &*call.file == "src/Job.java")));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn call_hierarchy_ignores_declarations_and_the_method_itself() {
        let dir = temp_workspace("call-declarations");
        fs::write(
            dir.join("src/A.java"),
            "package app;\n\nclass A {\n    void save() {\n        helper();\n    }\n    void helper() {\n    }\n}\n",
        )
        .unwrap();
        fs::write(
            dir.join("src/B.java"),
            "package app;\n\nclass B {\n    void save() {\n    }\n}\n",
        )
        .unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(&mut state, &dir, &["src/A.java", "src/B.java"]);
        let req = DefinitionRequest {
            file: "src/A.java".into(),
            line: 4,
            column: 10,
            word: "save".into(),
            line_text: "    void save() {".into(),
            receiver: None,
        };
        let body = "    void save() {\n        helper();\n    }";
        let result = answer_call(&state, &req, body);
        let _ = fs::remove_dir_all(&dir);

        assert!(result.callers.is_empty(), "同名方法的声明不是调用者：{:?}", result.callers);
        let callees: Vec<(&str, u32)> = result
            .callees
            .iter()
            .map(|item| (item.file.as_str(), item.line))
            .collect();
        assert_eq!(callees, vec![("src/A.java", 7)], "只应有 helper，不含 save 自己");
    }

    #[test]
    fn resetting_the_index_drops_callers_and_subtypes() {
        let dir = temp_workspace("stale-tables");
        fs::write(dir.join("src/Job.java"), "class Job extends Base {\n    void run() {\n        save();\n    }\n}\n").unwrap();
        let mut state = IndexState {
            root: Some(dir.clone()),
            files_ready: true,
            ..Default::default()
        };
        apply(&mut state, &dir, &["src/Job.java"]);
        assert!(!state.callers.is_empty() && !state.subtypes.is_empty());
        let _ = fs::remove_dir_all(&dir);

        reset_tables(&mut state);
        assert!(state.callers.is_empty(), "{:?}", state.callers.keys().collect::<Vec<_>>());
        assert!(state.subtypes.is_empty());
        assert!(state.files.is_empty() && state.by_name.is_empty() && state.all.is_empty());
    }

    fn match_at(file: &str, text: &str) -> crate::types::SearchMatch {
        crate::types::SearchMatch {
            file: file.into(),
            line: 1,
            column: 1,
            end_column: 2,
            text: text.into(),
            text_offset: 0,
            match_text: "save".into(),
        }
    }

    fn request(file: &str, word: &str) -> DefinitionRequest {
        DefinitionRequest {
            file: file.to_string(),
            line: 1,
            column: 1,
            word: word.to_string(),
            line_text: String::new(),
            receiver: None,
        }
    }

    fn assert_consistent(state: &IndexState) {
        for symbol in &state.all {
            assert!(state.files.contains_key(symbol.file.as_ref()), "悬空符号 {}", symbol.id());
        }
        let mut listed = 0;
        for (name, symbols) in &state.by_name {
            assert!(!symbols.is_empty(), "空的名字桶 {name}");
            for symbol in symbols {
                assert_eq!(&symbol.name, name);
                assert!(state.files.contains_key(symbol.file.as_ref()), "名字桶里的悬空符号 {}", symbol.id());
            }
            listed += symbols.len();
        }
        assert_eq!(listed, state.all.len());
        for (base, files) in &state.by_base {
            assert!(!files.is_empty(), "空的文件名桶 {base}");
            for file in files {
                assert_eq!(&base_name(file), base);
                assert!(state.files.contains_key(file));
            }
        }
    }

    fn rss_mb() -> u64 {
        std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .ok()
            .and_then(|out| String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok())
            .unwrap_or(0)
            / 1024
    }

    /// 手动基准，不参与常规测试：
    /// GLANCE_BENCH_ROOT=/path/to/repo cargo test --release --offline bench_ -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_index_and_search() {
        use std::time::Instant;
        let Ok(root) = std::env::var("GLANCE_BENCH_ROOT") else {
            return;
        };
        let root = PathBuf::from(root);
        let base_rss = rss_mb();

        let started = Instant::now();
        let all_files = list_files(&root);
        println!("list_files    {} files  {:?}  rss {} MB", all_files.len(), started.elapsed(), rss_mb());

        let candidates: Vec<String> = all_files
            .iter()
            .filter(|file| is_symbol_source(file))
            .take(MAX_FILES)
            .cloned()
            .collect();
        let started = Instant::now();
        let mut state = IndexState::default();
        let cache_path = std::env::temp_dir().join(format!("glance-bench-index-{}.bin", std::process::id()));
        let mut writer = cache::Writer::create(&cache_path, &root);
        for batch in candidates.chunks(96) {
            for mut record in parse_batch(&root, batch) {
                record.symbols = build_symbols(&record);
                record.parsed.symbols = Vec::new();
                if let Some(writer) = writer.as_mut() {
                    writer.write(&record);
                }
                insert_prebuilt(&mut state, record);
            }
        }
        if let Some(writer) = writer {
            writer.finish();
        }
        println!(
            "index         {} source files  {} symbols  {:?}  rss {} MB (+{} MB over start)",
            state.files.len(),
            state.all.len(),
            started.elapsed(),
            rss_mb(),
            rss_mb().saturating_sub(base_rss)
        );

        let size_mb = std::fs::metadata(&cache_path).map(|meta| meta.len()).unwrap_or(0) / 1_000_000;
        let started = Instant::now();
        let cached = cache::load(&cache_path, &root).unwrap_or_default();
        let load_elapsed = started.elapsed();
        let started = Instant::now();
        let mut warm = IndexState::default();
        let mut reused = 0usize;
        for (path, entry) in cached {
            reused += 1;
            insert_prebuilt(
                &mut warm,
                FileRecord {
                    path,
                    mtime_ms: entry.mtime_ms,
                    size: entry.size,
                    symbols: entry.symbols,
                    parsed: entry.parsed,
                },
            );
        }
        println!(
            "reopen        {} files  cache {} MB  load {:?}  rebuild {:?}  symbols {}",
            reused,
            size_mb,
            load_elapsed,
            started.elapsed(),
            warm.all.len()
        );
        drop(warm);
        let _ = std::fs::remove_file(&cache_path);

        let calls: usize = state.files.values().map(|record| record.parsed.calls.len()).sum();
        let call_bytes: usize = state
            .files
            .values()
            .flat_map(|record| record.parsed.calls.iter())
            .map(|(_, name)| 32 + name.len() + 16)
            .sum();
        let caller_links: usize = state.callers.values().map(|list| list.len()).sum();
        let caller_bytes: usize = state
            .callers
            .iter()
            .map(|(name, list)| 24 + name.len() + 16 + list.iter().map(|item| 32 + item.file.len() + 16).sum::<usize>())
            .sum();
        let symbol_bytes: usize = state
            .all
            .iter()
            .map(|item| {
                item.id().len()
                    + item.name.len()
                    + item.kind.len()
                    + item.file.len()
                    + item.signature.len()
                    + item.doc.as_ref().map(|doc| doc.len()).unwrap_or(0)
                    + item.language.len()
                    + item.container.as_ref().map(|c| c.len()).unwrap_or(0)
                    + 12 * 16
                    + 120
            })
            .sum();
        let field = |pick: &dyn Fn(&SymbolInfo) -> usize| {
            state.all.iter().map(|symbol| pick(symbol)).sum::<usize>() / 1_000_000
        };
        println!(
            "symbol fields (MB, one copy)  doc {}  signature {}  id {}  file {}  name {}  container {}",
            field(&|s| s.doc.as_ref().map(|d| d.len()).unwrap_or(0)),
            field(&|s| s.signature.len()),
            field(&|s| s.id().len()),
            field(&|s| s.file.len()),
            field(&|s| s.name.len()),
            field(&|s| s.container.as_ref().map(|c| c.len()).unwrap_or(0)),
        );
        let doc_symbols = state.all.iter().filter(|s| s.doc.is_some()).count();
        println!("symbols with doc {} / {}", doc_symbols, state.all.len());
        println!(
            "memory model  parsed.calls {} entries ~{} MB | callers {} links ~{} MB | one copy of symbols ~{} MB (x3 stored)",
            calls,
            call_bytes / 1_000_000,
            caller_links,
            caller_bytes / 1_000_000,
            symbol_bytes / 1_000_000
        );
        let started = Instant::now();
        for _ in 0..20 {
            let _ = workspace_symbols(&state, "service", 100);
        }
        println!("workspace_symbols x20  {:?}", started.elapsed());

        // 模拟 git checkout 一次改动 N 个文件：把记录的时间戳作废，让增量更新必须重新解析。
        let paths: Vec<String> = state.files.keys().take(500).cloned().collect();
        for path in &paths {
            state.files.get_mut(path).unwrap().mtime_ms = -1.0;
        }
        let started = Instant::now();
        apply_changes(&mut state, &root, &paths);
        println!("incremental   {} changed files  {:?}", paths.len(), started.elapsed());

        let files = Arc::new(all_files);
        for query in ["return", "zzzNotInAnyFile12345"] {
            let options = crate::types::SearchOptions {
                query: query.to_string(),
                case_sensitive: false,
                whole_word: false,
                regex: false,
                include: String::new(),
                exclude: String::new(),
            };
            let mut times = Vec::new();
            let mut hits = 0;
            for _ in 0..3 {
                let started = Instant::now();
                let result = crate::search::search_files(
                    &root,
                    &options,
                    Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    Some(files.clone()),
                );
                hits = result.matches.len();
                times.push(started.elapsed());
            }
            times.sort();
            println!("search '{query}'  {hits} hits  median {:?}  (all {:?})", times[1], times);
        }
        let started = Instant::now();
        for _ in 0..20 {
            let _ = files.as_ref().clone();
        }
        println!("file list clone x20  {:?}", started.elapsed());
    }
}
