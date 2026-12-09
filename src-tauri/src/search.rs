use crate::files::{decode_text, is_binary, HIDDEN_DIRS};
use crate::types::{SearchMatch, SearchOptions, SearchResult};
use globset::{Glob, GlobSet, GlobSetBuilder};
use ignore::{WalkBuilder, WalkState};
use rayon::prelude::*;
use regex::{Regex, RegexBuilder};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MAX_FILE_SIZE: u64 = 2 * 1024 * 1024;
const MAX_RESULTS: usize = 4000;
const MAX_PER_FILE: usize = 400;
const MAX_PER_LINE: usize = 24;
// 超长行（压缩后的 js 等）只返回命中附近的一段文本，避免每处命中都复制整行。
const MAX_LINE_TEXT: usize = 320;
const WINDOW_BEFORE: usize = 120;
const WINDOW_AFTER: usize = 200;

struct ThreadFiles {
    local: Vec<String>,
    out: Arc<Mutex<Vec<String>>>,
}

impl Drop for ThreadFiles {
    fn drop(&mut self) {
        if self.local.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.out.lock() {
            guard.append(&mut self.local);
        }
    }
}

pub fn list_files(root: &Path) -> Vec<String> {
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        // 不在 git 仓库里的目录一样认 .gitignore：ignore crate 默认只在仓库内生效，
        // 那样普通文件夹里的 build/ 产物会全部进索引和搜索。
        .require_git(false)
        .ignore(true)
        .parents(true)
        .follow_links(false);
    builder.filter_entry(|entry| {
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            let name = entry.file_name().to_string_lossy();
            if name == ".git" || HIDDEN_DIRS.contains(&name.as_ref()) {
                return false;
            }
        }
        true
    });
    // 每个扫描线程先攒在自己的数组里，结束时再合并一次。逐个文件抢锁会把并行走目录拖成串行。
    let files = Arc::new(Mutex::new(Vec::new()));
    builder.build_parallel().run({
        let files = Arc::clone(&files);
        move || {
            let mut bucket = ThreadFiles {
                local: Vec::new(),
                out: Arc::clone(&files),
            };
            Box::new(move |result| {
                let Ok(entry) = result else {
                    return WalkState::Continue;
                };
                if !entry.file_type().map(|kind| kind.is_file()).unwrap_or(false) {
                    return WalkState::Continue;
                }
                let Ok(path) = entry.path().strip_prefix(root) else {
                    return WalkState::Continue;
                };
                let path = path.to_string_lossy().replace('\\', "/");
                if !path.starts_with(".git/") && path != ".DS_Store" {
                    bucket.local.push(path);
                }
                WalkState::Continue
            })
        }
    });
    let mut files = match Arc::try_unwrap(files) {
        Ok(mutex) => mutex.into_inner().unwrap_or_default(),
        Err(arc) => std::mem::take(&mut *arc.lock().unwrap()),
    };
    files.sort();
    files
}

/// 把一项包含/排除写法展开成 glob。`src/`、`docs` 这类目录写法要连同里面的文件一起匹配，
/// 否则用户写了目录名却一个文件也筛不到。
fn glob_patterns(part: &str) -> Vec<String> {
    let part = part.trim().trim_start_matches("./");
    let dir_only = part.ends_with('/');
    let part = part.trim_end_matches('/');
    if part.is_empty() {
        return Vec::new();
    }
    let base = if part.contains('/') {
        part.to_string()
    } else {
        format!("**/{part}")
    };
    if dir_only {
        return vec![format!("{base}/**")];
    }
    if part.contains(['*', '?', '[', '{']) {
        vec![base]
    } else {
        vec![format!("{base}/**"), base]
    }
}

fn build_glob_set(value: &str) -> Option<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    let mut any = false;
    for part in value.split(',') {
        for pattern in glob_patterns(part) {
            if let Ok(glob) = Glob::new(&pattern) {
                builder.add(glob);
                any = true;
            }
        }
    }
    if !any {
        return None;
    }
    builder.build().ok()
}

fn compile_pattern(options: &SearchOptions) -> Result<Regex, String> {
    let mut pattern = if options.regex {
        options.query.clone()
    } else {
        regex::escape(&options.query)
    };
    if options.whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .multi_line(false)
        .build()
        .map_err(|error| format!("正则表达式无效：{error}"))
}

/// 整段文本上的匹配结果是逐行匹配结果的超集，才能用来提前排除文件。
/// 只有 ^、$ 这类依赖「行」这一上下文的写法例外，保守起见带 (?flags) 的也不用。
fn can_prefilter(options: &SearchOptions) -> bool {
    !options.regex
        || !["^", "$", "\\A", "\\z", "\\Z", "(?"]
            .iter()
            .any(|token| options.query.contains(token))
}

fn utf16_column(text: &str, byte_index: usize) -> u32 {
    text[..byte_index].encode_utf16().count() as u32 + 1
}

fn search_one(
    root: &Path,
    rel: &str,
    regex: &Regex,
    include: Option<&GlobSet>,
    exclude: Option<&GlobSet>,
    total: &AtomicUsize,
    canceled: &AtomicBool,
    capped: &AtomicBool,
    prefilter: bool,
) -> Vec<SearchMatch> {
    if canceled.load(Ordering::Relaxed) || total.load(Ordering::Relaxed) >= MAX_RESULTS {
        return Vec::new();
    }
    if let Some(include) = include {
        if !include.is_match(rel) {
            return Vec::new();
        }
    }
    if let Some(exclude) = exclude {
        if exclude.is_match(rel) {
            return Vec::new();
        }
    }
    let path = root.join(rel);
    // 打开后用 fstat 取大小并预留缓冲区：每个文件少一次 stat 系统调用，也避免读取过程中反复扩容。
    let Ok(mut file) = std::fs::File::open(&path) else {
        return Vec::new();
    };
    let Ok(metadata) = file.metadata() else {
        return Vec::new();
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE_SIZE {
        return Vec::new();
    }
    let mut buffer = Vec::with_capacity(metadata.len() as usize + 1);
    if file.read_to_end(&mut buffer).is_err() {
        return Vec::new();
    }
    if is_binary(&buffer) {
        return Vec::new();
    }
    let text = decode_text(&buffer).text;
    // 绝大多数文件根本没有命中。逐行调用正则的开销按行数累计，先对整段文本判断一次，没命中就跳过。
    if prefilter && !regex.is_match(&text) {
        return Vec::new();
    }
    let mut matches = Vec::new();
    // 每个文件最多 MAX_PER_FILE 处；这个计数要跨行累计，不能每行重置。
    let mut found = 0;
    for (line_index, line) in text.lines().enumerate() {
        if canceled.load(Ordering::Relaxed) {
            break;
        }
        let long_line = line.len() > MAX_LINE_TEXT && line.encode_utf16().count() > MAX_LINE_TEXT;
        for (line_found, capture) in regex.find_iter(line).enumerate() {
            if canceled.load(Ordering::Relaxed) || total.load(Ordering::Relaxed) >= MAX_RESULTS {
                break;
            }
            if found >= MAX_PER_FILE || line_found >= MAX_PER_LINE {
                capped.store(true, Ordering::Relaxed);
                break;
            }
            let start = capture.start();
            let end = capture.end();
            let (line_text, text_offset) = if long_line {
                let mut window_start = start.saturating_sub(WINDOW_BEFORE);
                while !line.is_char_boundary(window_start) {
                    window_start -= 1;
                }
                let mut window_end = (end + WINDOW_AFTER).min(line.len());
                while !line.is_char_boundary(window_end) {
                    window_end += 1;
                }
                (
                    line[window_start..window_end].to_string(),
                    line[..window_start].encode_utf16().count() as u32,
                )
            } else {
                (line.to_string(), 0)
            };
            matches.push(SearchMatch {
                file: rel.to_string(),
                line: line_index as u32 + 1,
                column: utf16_column(line, start),
                end_column: utf16_column(line, end),
                text: line_text,
                text_offset,
                match_text: capture.as_str().to_string(),
            });
            total.fetch_add(1, Ordering::Relaxed);
            found += 1;
        }
        if found >= MAX_PER_FILE {
            capped.store(true, Ordering::Relaxed);
            break;
        }
        if total.load(Ordering::Relaxed) >= MAX_RESULTS {
            break;
        }
    }
    matches
}

pub fn search_files(
    root: &Path,
    options: &SearchOptions,
    canceled: Arc<AtomicBool>,
    files: Option<Arc<Vec<String>>>,
) -> SearchResult {
    let started = Instant::now();
    if options.query.trim().is_empty() {
        return SearchResult {
            matches: Vec::new(),
            file_count: 0,
            truncated: false,
            elapsed_ms: 0,
            error: None,
        };
    }
    let regex = match compile_pattern(options) {
        Ok(regex) => regex,
        Err(error) => {
            return SearchResult {
                matches: Vec::new(),
                file_count: 0,
                truncated: false,
                elapsed_ms: started.elapsed().as_millis() as u64,
                error: Some(error),
            }
        }
    };
    let include = build_glob_set(&options.include);
    let exclude = build_glob_set(&options.exclude);
    let prefilter = can_prefilter(options);
    let files = files.unwrap_or_else(|| Arc::new(list_files(root)));
    let total = AtomicUsize::new(0);
    let capped = AtomicBool::new(false);
    let mut matches: Vec<SearchMatch> = files
        .par_iter()
        .flat_map_iter(|file| {
            search_one(
                root,
                file,
                &regex,
                include.as_ref(),
                exclude.as_ref(),
                &total,
                &canceled,
                &capped,
                prefilter,
            )
        })
        .collect();
    let truncated = total.load(Ordering::Relaxed) >= MAX_RESULTS || capped.load(Ordering::Relaxed);
    matches.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.column.cmp(&b.column))
    });
    let file_count = matches
        .iter()
        .map(|item| item.file.as_str())
        .collect::<HashSet<_>>()
        .len();
    SearchResult {
        matches,
        file_count,
        truncated,
        elapsed_ms: started.elapsed().as_millis() as u64,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn options(query: &str) -> SearchOptions {
        SearchOptions {
            query: query.to_string(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
            include: String::new(),
            exclude: String::new(),
        }
    }

    fn search(dir: &Path, query: &str) -> SearchResult {
        search_files(
            dir,
            &options(query),
            Arc::new(AtomicBool::new(false)),
            None,
        )
    }

    #[test]
    fn long_line_returns_window_around_match() {
        let dir = std::env::temp_dir().join(format!("glance-search-a-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let line = format!("{}{}{}", "x".repeat(5000), "needle", "y".repeat(5000));
        std::fs::write(dir.join("bundle.js"), &line).unwrap();

        let result = search(&dir, "needle");
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(result.matches.len(), 1);
        let hit = &result.matches[0];
        assert_eq!(hit.column, 5001);
        assert_eq!(hit.text_offset, (5000 - WINDOW_BEFORE) as u32);
        assert!(hit.text.len() <= WINDOW_BEFORE + "needle".len() + WINDOW_AFTER);
        let start = (hit.column - 1 - hit.text_offset) as usize;
        assert_eq!(&hit.text[start..start + "needle".len()], "needle");
    }

    #[test]
    fn short_line_keeps_full_text() {
        let dir = std::env::temp_dir().join(format!("glance-search-b-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app.ts"), "const needle = 1\n").unwrap();

        let result = search(&dir, "needle");
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(result.matches.len(), 1);
        let hit = &result.matches[0];
        assert_eq!(hit.text_offset, 0);
        assert_eq!(hit.text, "const needle = 1");
        assert_eq!(hit.column, 7);
    }

    #[test]
    fn caps_matches_per_file_across_lines() {
        let dir = std::env::temp_dir().join(format!("glance-search-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let content = "needle\n".repeat(MAX_PER_FILE + 100);
        std::fs::write(dir.join("many.txt"), content).unwrap();

        let result = search(&dir, "needle");
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(result.matches.len(), MAX_PER_FILE);
        assert!(result.truncated);
    }

    #[test]
    fn directory_names_in_filters_cover_their_files() {
        let set = build_glob_set("src/, docs, *.java").unwrap();
        assert!(set.is_match("src/main/App.kt"));
        assert!(set.is_match("module/docs/readme.md"));
        assert!(set.is_match("a/B.java"));
        assert!(!set.is_match("lib/App.kt"));
        let exclude = build_glob_set("**/target/**").unwrap();
        assert!(exclude.is_match("x/target/classes/A.class"));
        assert!(!exclude.is_match("x/src/A.java"));
        assert!(build_glob_set(" , ").is_none());
    }

    #[test]
    fn anchored_regexes_still_match_per_line_when_prefilter_is_skipped() {
        let dir = std::env::temp_dir().join(format!("glance-search-anchor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "first\r\nneedle\r\nlast needle\r\n").unwrap();
        let mut opts = options("^needle$");
        opts.regex = true;
        assert!(!can_prefilter(&opts));
        let result = search_files(&dir, &opts, Arc::new(AtomicBool::new(false)), None);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].line, 2);
        assert!(can_prefilter(&options("needle")));
        let mut plain = options("a.c");
        plain.regex = true;
        assert!(can_prefilter(&plain));
    }

    #[test]
    fn gbk_files_are_searchable_by_their_chinese_text() {
        let dir = std::env::temp_dir().join(format!("glance-search-gbk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (bytes, _, _) = encoding_rs::GBK.encode("// 用户登录校验\nint x = 1;\n");
        std::fs::write(dir.join("Login.java"), &bytes).unwrap();

        let result = search(&dir, "登录");
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].line, 1);
        assert_eq!(result.matches[0].column, 6);
    }

    #[test]
    fn gitignore_applies_outside_a_git_repository() {
        let dir = std::env::temp_dir().join(format!("glance-search-ignore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("build")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join(".gitignore"), "build/\n").unwrap();
        std::fs::write(dir.join("build/ignored.ts"), "needle\n").unwrap();
        std::fs::write(dir.join("src/kept.ts"), "needle\n").unwrap();

        let files = list_files(&dir);
        let result = search(&dir, "needle");
        std::fs::remove_dir_all(&dir).ok();

        assert!(files.contains(&"src/kept.ts".to_string()));
        assert!(!files.contains(&"build/ignored.ts".to_string()));
        let hit_files: Vec<&str> = result.matches.iter().map(|hit| hit.file.as_str()).collect();
        assert!(hit_files.contains(&"src/kept.ts"));
        assert!(!hit_files.contains(&"build/ignored.ts"));
    }

    #[test]
    fn source_in_build_dir_is_listed_and_searchable() {
        let dir = std::env::temp_dir().join(format!("glance-search-hidden-{}", std::process::id()));
        for name in ["build", ".mvn", "dist", "node_modules/pkg"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        std::fs::write(dir.join("build/compress.ts"), "export const buildNeedle = 1\n").unwrap();
        std::fs::write(dir.join(".mvn/maven.config"), "buildNeedle\n").unwrap();
        std::fs::write(dir.join("dist/bundle.js"), "var buildNeedle = 1\n").unwrap();
        std::fs::write(dir.join("node_modules/pkg/index.js"), "var buildNeedle = 1\n").unwrap();

        let files = list_files(&dir);
        let result = search(&dir, "buildNeedle");
        std::fs::remove_dir_all(&dir).ok();

        // build/ 与 .mvn/ 常常是纳入版本管理的源码和配置，不能按名字一刀切藏起来。
        assert!(files.contains(&"build/compress.ts".to_string()));
        assert!(files.contains(&".mvn/maven.config".to_string()));
        assert!(!files.contains(&"dist/bundle.js".to_string()));
        assert!(!files.contains(&"node_modules/pkg/index.js".to_string()));
        let hit_files: Vec<&str> = result.matches.iter().map(|hit| hit.file.as_str()).collect();
        assert!(hit_files.contains(&"build/compress.ts"));
        assert!(hit_files.contains(&".mvn/maven.config"));
        assert!(hit_files.iter().all(|file| !file.starts_with("dist/") && !file.starts_with("node_modules/")));
    }
}
