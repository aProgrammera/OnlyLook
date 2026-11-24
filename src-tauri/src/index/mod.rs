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
    pub file: String,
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
    pub parsed: types::ParsedFile,
}

pub struct IndexState {
    pub root: Option<PathBuf>,
    pub generation: u64,
    /// 扫描阶段顺带记录的全部文件，供命令面板复用，避免二次遍历工作区。
    pub all_files: Vec<String>,
    pub files_ready: bool,
    pub files: HashMap<String, FileRecord>,
    pub by_name: HashMap<String, Vec<SymbolInfo>>,
    pub by_base: HashMap<String, Vec<String>>,
    pub all: Vec<SymbolInfo>,
    /// tsconfig / jsconfig `paths` 别名：`(路径模式, 工作区相对目标模式)`。
    pub aliases: Vec<(String, String)>,
    /// 父类型简单名 → 直接子类型。和符号表一起增减。
    pub subtypes: HashMap<String, Vec<SubtypeLink>>,
    /// 被调名字 → 调用出现的位置。查询时再归到包住它的方法上。
    pub callers: HashMap<String, Vec<CallerLink>>,
    pub status: IndexStatus,
}

impl Default for IndexState {
    fn default() -> Self {
        Self {
            root: None,
            generation: 0,
            all_files: Vec::new(),
            files_ready: false,
            files: HashMap::new(),
            by_name: HashMap::new(),
            by_base: HashMap::new(),
            all: Vec::new(),
            aliases: Vec::new(),
            subtypes: HashMap::new(),
            callers: HashMap::new(),
            status: IndexStatus::default(),
        }
    }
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
                ',' if chars.clone().skip_while(|next| next.is_whitespace()).next().map(|next| next == '}' || next == ']') == Some(true) => {}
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

pub fn start_indexing(app: AppHandle, index: Arc<Mutex<IndexState>>, root: PathBuf) {
    let generation = {
        let mut state = index.lock().unwrap();
        state.generation += 1;
        state.root = Some(root.clone());
        state.aliases = load_path_aliases(&root);
        state.all_files = Vec::new();
        state.files_ready = false;
        state.files.clear();
        state.by_name.clear();
        state.by_base.clear();
        state.all.clear();
        state.status = IndexStatus {
            phase: "scanning".into(),
            ..Default::default()
        };
        emit_status(&app, &state);
        state.generation
    };

    std::thread::spawn(move || {
        let all_files = list_files(&root);
        let candidates: Vec<String> = all_files
            .iter()
            .filter(|file| is_symbol_source(file))
            .take(MAX_FILES)
            .cloned()
            .collect();
        let truncated = candidates.len() == MAX_FILES;
        {
            let mut state = index.lock().unwrap();
            if state.generation != generation {
                return;
            }
            state.all_files = all_files;
            state.files_ready = true;
            state.status.phase = "indexing".into();
            state.status.files_total = candidates.len();
            state.status.truncated = truncated;
            emit_status(&app, &state);
        }

        let batch_size = 96;
        let mut done = 0usize;
        let mut last_emit = std::time::Instant::now();
        for batch in candidates.chunks(batch_size) {
            {
                let state = index.lock().unwrap();
                if state.generation != generation {
                    return;
                }
            }
            let parsed_records: Vec<FileRecord> = batch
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
                        parsed: parsers::parse_file(file, &text),
                    })
                })
                .collect();
            {
                let mut state = index.lock().unwrap();
                if state.generation != generation {
                    return;
                }
                for record in parsed_records {
                    add_record(&mut state, record);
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

        let mut state = index.lock().unwrap();
        if state.generation != generation {
            return;
        }
        state.status.phase = "ready".into();
        state.status.files_done = state.status.files_total;
        state.status.symbols = state.all.len();
        emit_status(&app, &state);
    });
}

fn base_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(path)
        .to_lowercase()
}

fn symbol_id(path: &str, symbol: &types::ParsedSymbol) -> String {
    format!("{}:{}:{}:{}", path, symbol.line, symbol.column, symbol.name)
}

fn symbol_info(record: &FileRecord, symbol: &types::ParsedSymbol) -> SymbolInfo {
    SymbolInfo {
        id: symbol_id(&record.path, symbol),
        name: symbol.name.clone(),
        kind: symbol.kind.clone(),
        file: record.path.clone(),
        line: symbol.line,
        column: symbol.column,
        end_line: symbol.end_line,
        end_column: symbol.end_column,
        container: symbol.container.clone(),
        signature: symbol.signature.clone(),
        doc: symbol.doc.clone(),
        language: record.parsed.language.clone(),
        package_name: record.parsed.package_name.clone(),
        depth: symbol.depth,
        search_key: format!(
            "{} {} {}",
            symbol.name,
            symbol.container.as_deref().unwrap_or(""),
            record.path
        ),
    }
}

fn add_record(state: &mut IndexState, record: FileRecord) {
    remove_files(state, [record.path.clone()]);
    let base = base_name(&record.path);
    state
        .by_base
        .entry(base)
        .or_default()
        .push(record.path.clone());
    for symbol in &record.parsed.symbols {
        let info = symbol_info(&record, symbol);
        state
            .by_name
            .entry(info.name.clone())
            .or_default()
            .push(info.clone());
        state.all.push(info);
    }
    for (name, parents) in &record.parsed.relations {
        let Some(symbol) = record
            .parsed
            .symbols
            .iter()
            .find(|symbol| symbol.name == *name && is_type_kind(&symbol.kind))
        else {
            continue;
        };
        let link = SubtypeLink {
            file: record.path.clone(),
            name: name.clone(),
            line: symbol.line,
            column: symbol.column,
            kind: symbol.kind.clone(),
        };
        for parent in parents {
            state.subtypes.entry(parent.clone()).or_default().push(link.clone());
        }
    }
    for (line, name) in &record.parsed.calls {
        let list = state.callers.entry(name.clone()).or_default();
        if list.len() < 240 {
            list.push(CallerLink {
                file: record.path.clone(),
                line: *line,
            });
        }
    }
    state.files.insert(record.path.clone(), record);
}

/// 按批摘除文件：全量符号表只整体扫一遍，整棵目录消失时不会每删一个文件就卡一下。
fn remove_files(state: &mut IndexState, paths: impl IntoIterator<Item = String>) {
    let mut ids: HashSet<String> = HashSet::new();
    let mut names: Vec<String> = Vec::new();
    let mut removed = HashSet::new();
    for path in paths {
        let Some(record) = state.files.remove(&path) else {
            continue;
        };
        for symbol in &record.parsed.symbols {
            ids.insert(symbol_id(&record.path, symbol));
            names.push(symbol.name.clone());
        }
        let base = base_name(&record.path);
        if let Some(list) = state.by_base.get_mut(&base) {
            list.retain(|item| item != &path);
            if list.is_empty() {
                state.by_base.remove(&base);
            }
        }
        removed.insert(path);
    }
    if !removed.is_empty() {
        for list in state.subtypes.values_mut() {
            list.retain(|item| !removed.contains(&item.file));
        }
        state.subtypes.retain(|_, list| !list.is_empty());
        for list in state.callers.values_mut() {
            list.retain(|item| !removed.contains(&item.file));
        }
        state.callers.retain(|_, list| !list.is_empty());
    }
    if ids.is_empty() {
        return;
    }
    for name in names {
        if let Some(list) = state.by_name.get_mut(&name) {
            list.retain(|item| !ids.contains(&item.id));
            if list.is_empty() {
                state.by_name.remove(&name);
            }
        }
    }
    state.all.retain(|item| !ids.contains(&item.id));
}

/// watcher 事件增量维护文件清单，让搜索与命令面板复用的缓存始终新鲜。
fn maintain_all_files(state: &mut IndexState, path: &str, abs_path: &Path) {
    if path.is_empty() {
        return;
    }
    // 与 list_files 的 follow_links(false) 保持一致：符号链接不算文件。
    match fs::symlink_metadata(abs_path) {
        Ok(meta) if meta.is_file() => {
            if let Err(pos) = state
                .all_files
                .binary_search_by(|probe| probe.as_str().cmp(path))
            {
                state.all_files.insert(pos, path.to_string());
            }
        }
        Ok(meta) if meta.is_dir() => {
            // 目录新建/改名未必伴随每个子文件的事件，重扫该子树补齐。
            let prefix = format!("{path}/");
            state.all_files.retain(|file| !file.starts_with(&prefix));
            for sub in list_files(abs_path) {
                let full = format!("{prefix}{sub}");
                if let Err(pos) = state.all_files.binary_search(&full) {
                    state.all_files.insert(pos, full);
                }
            }
        }
        _ => {
            let prefix = format!("{path}/");
            state
                .all_files
                .retain(|file| file != path && !file.starts_with(&prefix));
        }
    }
}

pub fn invalidate(app: &AppHandle, index: &Arc<Mutex<IndexState>>, paths: &[String]) {
    let mut state = index.lock().unwrap();
    let Some(root) = state.root.clone() else {
        return;
    };
    apply_changes(&mut state, &root, paths);
    state.status.symbols = state.all.len();
    emit_status(app, &state);
}

fn apply_changes(state: &mut IndexState, root: &Path, paths: &[String]) {
    if paths.iter().any(|path| path == "tsconfig.json" || path == "jsconfig.json") {
        state.aliases = load_path_aliases(root);
    }
    for path in paths {
        if state.files_ready {
            maintain_all_files(state, path, &root.join(path));
        }
    }
    // 目录新建、改名、移到废纸篓只上报目录自身，子文件没有独立事件，整棵子树重新对账。
    // 先处理目录：整棵消失的子树批量摘除后，同批的子文件删除事件就是空操作。
    for path in paths {
        if is_symbol_source(path) {
            continue;
        }
        let prefix = format!("{path}/");
        if root.join(path).is_dir() || state.files.keys().any(|file| file.starts_with(&prefix)) {
            reconcile_subtree(state, root, path);
        }
    }
    for path in paths {
        if is_symbol_source(path) {
            refresh_file(state, root, path);
        }
    }
}

fn reconcile_subtree(state: &mut IndexState, root: &Path, dir: &str) {
    let prefix = format!("{dir}/");
    let abs_dir = root.join(dir);
    if !abs_dir.is_dir() {
        let gone: Vec<String> = state
            .files
            .keys()
            .filter(|file| file.starts_with(&prefix))
            .cloned()
            .collect();
        remove_files(state, gone);
        return;
    }
    let indexed: Vec<String> = state
        .files
        .keys()
        .filter(|file| file.starts_with(&prefix))
        .cloned()
        .collect();
    for file in indexed {
        refresh_file(state, root, &file);
    }
    for file in list_files(&abs_dir) {
        refresh_file(state, root, &format!("{prefix}{file}"));
    }
}

/// 单个文件与磁盘对账：没变则跳过，变了重新解析，消失了则移除。
fn refresh_file(state: &mut IndexState, root: &Path, path: &str) {
    let abs_path = root.join(path);
    if let Some(existing) = state.files.get(path).cloned() {
        if let Some((mtime, size)) = metadata_mtime(&abs_path) {
            // 只看 mtime 会漏掉 cp -p / rsync -a 这类保留时间戳的替换，同时比较大小更稳。
            if (existing.mtime_ms - mtime).abs() < 1.0 && existing.size == size {
                return;
            }
        }
    }
    match metadata_mtime(&abs_path) {
            Some((mtime, size)) if size <= MAX_FILE_SIZE => {
                let Ok(raw) = read_raw_file(&abs_path, MAX_FILE_SIZE as usize) else {
                    return;
                };
                if raw.binary {
                    return;
                }
                let text = text_from_buffer(&raw.buffer);
                let parsed = parsers::parse_file(path, &text);
                add_record(
                    state,
                    FileRecord {
                        path: path.to_string(),
                        mtime_ms: mtime,
                        size,
                        parsed,
                    },
                );
            }
            _ => remove_files(state, [path.to_string()]),
        }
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

/// 跳转高亮落在名字上，而不是整段方法体。
fn location(symbol: &SymbolInfo) -> SymbolLocation {
    SymbolLocation {
        file: symbol.file.clone(),
        line: symbol.line,
        column: symbol.column,
        end_line: symbol.line,
        end_column: symbol.column + symbol.name.encode_utf16().count() as u32,
        preview: symbol.signature.clone(),
        kind: symbol.kind.clone(),
        container: symbol.container.clone(),
        signature: Some(symbol.signature.clone()),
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
    let mut index = chars.len() - 1;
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
    if start == end && start > 0 {
        start -= 1;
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
    for candidate in state.files.keys() {
        if candidate == clean
            || candidate.ends_with(&format!("/{clean}"))
            || candidate.ends_with(&format!("/{clean}.py"))
            || candidate.ends_with(&format!("/{slash}.py"))
            || candidate.ends_with(&format!("/{slash}/__init__.py"))
            || candidate.ends_with(&format!("/{slash}.java"))
            || candidate.ends_with(&format!("/{slash}.kt"))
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
    if let Some(symbol) = target_record.parsed.symbols.iter().find(|symbol| symbol.name == wanted) {
        let info = symbol_info(target_record, symbol);
        return Some(vec![location(&info)]);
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
        .parsed
        .symbols
        .iter()
        .filter(|symbol| is_type_kind(&symbol.kind) && symbol.line <= line && symbol.end_line >= line)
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
    let field = record.parsed.symbols.iter().find(|symbol| {
        symbol.name == *receiver
            && matches!(symbol.kind.as_str(), "field" | "property" | "variable" | "constant")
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
    is_type_kind(&symbol.kind)
        || (symbol.container.is_none()
            && matches!(
                symbol.kind.as_str(),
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
    let visible: Vec<&SymbolInfo> = symbols.iter().filter(|symbol| bare_name(symbol)).collect();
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
        .map(|symbols| symbols.iter().filter(|symbol| is_type_kind(&symbol.kind)).collect())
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
                    .filter(|symbol| symbol.file == target && is_type_kind(&symbol.kind))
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
                .is_some_and(|package| stars.iter().any(|star| *star == package))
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
        .filter(|symbol| {
            symbol.container.is_none()
                && matches!(symbol.kind.as_str(), "function" | "procedure" | "constant" | "variable")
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
        .filter(|symbol| {
            types.iter().any(|owner| {
                symbol.container.as_deref() == Some(owner.name.as_str()) && owner.file == symbol.file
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
    let mut hits: Vec<&SymbolInfo> = symbols.iter().filter(|symbol| symbol.kind == "statement").collect();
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
    let mut types: Vec<&types::ParsedSymbol> = record
        .parsed
        .symbols
        .iter()
        .filter(|symbol| is_type_kind(&symbol.kind) && symbol.line <= line && symbol.end_line >= line)
        .collect();
    types.sort_by_key(|symbol| symbol.end_line.saturating_sub(symbol.line));
    types.into_iter().map(|symbol| symbol.name.clone()).collect()
}

fn declaration_at(record: &FileRecord, word: &str, line: u32, column: u32) -> Option<SymbolLocation> {
    let symbol = record.parsed.symbols.iter().find(|symbol| {
        symbol.name == word
            && symbol.line == line
            && column >= symbol.column
            && column <= symbol.column + symbol.name.encode_utf16().count() as u32
    })?;
    Some(location(&symbol_info(record, symbol)))
}

/// 当前类的成员，以及本文件顶层的声明。别的类里的同名方法不在作用域里。
fn in_scope_locations(record: &FileRecord, word: &str, line: u32) -> Vec<SymbolLocation> {
    for type_name in enclosing_type_names(record, line) {
        let members: Vec<&types::ParsedSymbol> = record
            .parsed
            .symbols
            .iter()
            .filter(|symbol| symbol.name == word && symbol.container.as_deref() == Some(type_name.as_str()))
            .collect();
        if !members.is_empty() {
            let mut chosen: Vec<SymbolLocation> = members
                .iter()
                .map(|symbol| location(&symbol_info(record, symbol)))
                .collect();
            by_line(&mut chosen);
            chosen.truncate(6);
            return chosen;
        }
    }
    let file_level: Vec<&types::ParsedSymbol> = record
        .parsed
        .symbols
        .iter()
        .filter(|symbol| symbol.name == word && symbol.container.is_none())
        .collect();
    if file_level.is_empty() {
        return Vec::new();
    }
    let kind = file_level[0].kind.as_str();
    if file_level.len() == 1 || file_level.iter().all(|symbol| symbol.kind == kind) {
        let mut chosen: Vec<SymbolLocation> = file_level
            .iter()
            .map(|symbol| location(&symbol_info(record, symbol)))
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
    if state.by_name.get(&word).is_none() {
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
            .find(|symbol| symbol.file == file && is_type_kind(&symbol.kind))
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
        let Some(record) = state.files.get(&file) else {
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
        .get(&origin.file)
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

fn enclosing_callable(record: &FileRecord, line: u32) -> Option<&types::ParsedSymbol> {
    record
        .parsed
        .symbols
        .iter()
        .filter(|symbol| is_callable(&symbol.kind) && symbol.line <= line && symbol.end_line >= line)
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
            if let Some(symbol) = record.parsed.symbols.iter().find(|symbol| {
                symbol.name == word && symbol.line == item.line && is_callable(&symbol.kind)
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
                    file: item.file.clone(),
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
        let key = format!("{}:{}:{}", item.file, symbol.line, symbol.name);
        if !seen.insert(key) {
            continue;
        }
        callers.push(location(&symbol_info(record, symbol)));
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
    for i in 0..chars.len() {
        if utf16_at[i] >= target {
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
        .parsed
        .symbols
        .iter()
        .find(|symbol| symbol.line == first.line && symbol.column == first.column);
    let kind = parsed.map(|symbol| symbol.kind.as_str()).unwrap_or(first.kind.as_str());
    let container = parsed.and_then(|symbol| symbol.container.clone()).or_else(|| first.container.clone());
    let signature = parsed
        .map(|symbol| symbol.signature.clone())
        .or_else(|| first.signature.clone())
        .unwrap_or_else(|| first.preview.clone());
    let doc = parsed.and_then(|symbol| symbol.doc.clone());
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
                .parsed
                .symbols
                .iter()
                .map(|symbol| symbol_info(record, symbol))
                .collect()
        })
        .unwrap_or_default()
}

/// query 需预先小写化；target 流式扫描，不做任何堆分配。
fn fuzzy_score(query: &[char], target: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let mut score = 0i32;
    let mut qi = 0usize;
    let mut previous: Option<usize> = None;
    let mut prev_char: Option<char> = None;
    for (index, ch) in target.chars().enumerate() {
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
    // 只留前 limit 名。短查询会命中几乎所有符号，全量收集再排序会按符号总数放大。
    let mut best: std::collections::BinaryHeap<std::cmp::Reverse<(i32, std::cmp::Reverse<usize>)>> =
        std::collections::BinaryHeap::with_capacity(limit + 1);
    for (index, symbol) in state.all.iter().enumerate() {
        let Some(score) = fuzzy_score(&query, &symbol.search_key) else {
            continue;
        };
        let candidate = std::cmp::Reverse((score, std::cmp::Reverse(index)));
        if best.len() < limit {
            best.push(candidate);
            continue;
        }
        if let Some(std::cmp::Reverse((worst, std::cmp::Reverse(worst_index)))) = best.peek() {
            if score > *worst || (score == *worst && index < *worst_index) {
                best.pop();
                best.push(candidate);
            }
        }
    }
    let mut ranked: Vec<(i32, usize)> = best
        .into_iter()
        .map(|std::cmp::Reverse((score, std::cmp::Reverse(index)))| (score, index))
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked
        .into_iter()
        .map(|(_, index)| state.all[index].clone())
        .collect()
}

pub struct ReferencePlan {
    pub root: PathBuf,
    pub files: Option<Vec<String>>,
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
            Some(state.all_files.clone())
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
        assert_eq!(fuzzy_score(&q("foo"), "foo"), Some(74));
        assert_eq!(fuzzy_score(&q("foo"), "FOO"), Some(74));
        assert_eq!(fuzzy_score(&q("fb"), "fooBar"), Some(54));
        assert_eq!(fuzzy_score(&q("fb"), "fBar"), Some(64));
        assert_eq!(fuzzy_score(&q("sb"), "src/bar"), Some(58));
        assert_eq!(fuzzy_score(&q(""), "anything"), Some(0));
        assert_eq!(fuzzy_score(&q("xyz"), "foo"), None);
        assert_eq!(fuzzy_score(&q("fo"), "oof"), None);
    }

    #[test]
    fn extract_word_uses_utf16_columns() {
        assert_eq!(extract_word("hello world", 1), "hello");
        assert_eq!(extract_word("hello world", 7), "world");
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
            all_files: vec!["src/a.rs".into(), "src/b.rs".into()],
            files_ready: true,
            ..Default::default()
        };

        fs::write(dir.join("src/c.rs"), "fn c() {}").unwrap();
        maintain_all_files(&mut state, "src/c.rs", &dir.join("src/c.rs"));
        maintain_all_files(&mut state, "src/c.rs", &dir.join("src/c.rs"));
        assert_eq!(state.all_files, vec!["src/a.rs", "src/b.rs", "src/c.rs"]);

        fs::remove_file(dir.join("src/a.rs")).unwrap();
        maintain_all_files(&mut state, "src/a.rs", &dir.join("src/a.rs"));
        assert_eq!(state.all_files, vec!["src/b.rs", "src/c.rs"]);

        fs::create_dir_all(dir.join("lib")).unwrap();
        fs::write(dir.join("lib/d.rs"), "fn d() {}").unwrap();
        maintain_all_files(&mut state, "lib", &dir.join("lib"));
        assert_eq!(state.all_files, vec!["lib/d.rs", "src/b.rs", "src/c.rs"]);

        fs::remove_dir_all(dir.join("src")).unwrap();
        maintain_all_files(&mut state, "src", &dir.join("src"));
        assert_eq!(state.all_files, vec!["lib/d.rs"]);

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
        assert_eq!(state.all_files, vec!["src/b/X.java", "src/b/inner/Y.java"]);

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
        assert!(state.all.iter().all(|symbol| symbol.file == "src/c/Z.java"));
        assert_eq!(state.all_files, vec!["src/c/Z.java"]);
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
        assert_eq!(state.all[0].id, before.id);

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
            .is_some_and(|calls| calls.iter().any(|call| call.file == "src/Job.java")));

        let _ = fs::remove_dir_all(&dir);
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
            assert!(state.files.contains_key(&symbol.file), "悬空符号 {}", symbol.id);
        }
        let mut listed = 0;
        for (name, symbols) in &state.by_name {
            assert!(!symbols.is_empty(), "空的名字桶 {name}");
            for symbol in symbols {
                assert_eq!(&symbol.name, name);
                assert!(state.files.contains_key(&symbol.file), "名字桶里的悬空符号 {}", symbol.id);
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
}
