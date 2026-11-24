use crate::lang::language_for_path;
use crate::types::{DirEntry, FileContent};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const TRUNCATE_AT: usize = 4 * 1024 * 1024;

/// 只按名字隐藏约定俗成的依赖与构建产物目录；build、.mvn 这类名字
/// 既可能是产物也可能是纳入版本管理的源码，交给 .gitignore 规则判断。
pub const HIDDEN_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "out",
    "release",
    "coverage",
    ".gradle",
    ".next",
    ".nuxt",
    "vendor",
    "Pods",
    "__pycache__",
    ".venv",
    "venv",
];

pub fn safe_join(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let candidate = root.join(rel);
    let canonical_root = fs::canonicalize(root).map_err(|error| error.to_string())?;
    let canonical = fs::canonicalize(&candidate).map_err(|error| error.to_string())?;
    if canonical == canonical_root || canonical.starts_with(&canonical_root) {
        Ok(canonical)
    } else {
        Err("路径在工作区之外".into())
    }
}

pub fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn mtime_ms(metadata: &fs::Metadata) -> f64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as f64)
        .unwrap_or(0.0)
}

pub fn is_binary(buffer: &[u8]) -> bool {
    buffer.iter().take(8000).any(|byte| *byte == 0)
}

pub struct RawFile {
    pub buffer: Vec<u8>,
    pub binary: bool,
    pub truncated: bool,
    pub size: u64,
}

pub fn read_raw_file(path: &Path, limit: usize) -> std::io::Result<RawFile> {
    let metadata = fs::metadata(path)?;
    let size = metadata.len();
    // 只读到 limit+1 字节即可判断截断，避免把超大文件整体装进内存。
    let mut buffer = Vec::new();
    fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut buffer)?;
    let binary = is_binary(&buffer);
    let truncated = buffer.len() > limit;
    buffer.truncate(limit);
    Ok(RawFile {
        buffer,
        binary,
        truncated,
        size,
    })
}

pub fn text_from_buffer(buffer: &[u8]) -> String {
    String::from_utf8_lossy(buffer)
        .trim_start_matches('\u{feff}')
        .to_string()
}

pub fn list_dir(root: &Path, rel: &str) -> Result<Vec<DirEntry>, String> {
    let dir = safe_join(root, rel)?;
    let entries = fs::read_dir(&dir).map_err(|error| error.to_string())?;
    let mut result = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".DS_Store" || HIDDEN_DIRS.contains(&name.as_str()) {
            continue;
        }
        let absolute = entry.path();
        let symlink = entry.file_type().map(|kind| kind.is_symlink()).unwrap_or(false);
        let metadata = match fs::metadata(&absolute) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        result.push(DirEntry {
            name,
            path: relative_path(root, &absolute),
            is_dir: metadata.is_dir(),
            size: metadata.len(),
            mtime_ms: mtime_ms(&metadata),
            symlink,
        });
    }
    result.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            return if a.is_dir {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            };
        }
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(result)
}

pub fn read_workspace_file(root: &Path, rel: &str) -> Result<FileContent, String> {
    let absolute = safe_join(root, rel)?;
    let metadata = fs::metadata(&absolute).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("不是一个文件".into());
    }
    let raw = read_raw_file(&absolute, TRUNCATE_AT).map_err(|error| error.to_string())?;
    Ok(FileContent {
        path: rel.to_string(),
        content: if raw.binary {
            String::new()
        } else {
            text_from_buffer(&raw.buffer)
        },
        size: raw.size,
        mtime_ms: mtime_ms(&metadata),
        language: language_for_path(rel),
        is_binary: raw.binary,
        truncated: raw.truncated,
        revision: None,
        revision_label: None,
    })
}

pub fn is_dir(path: &Path) -> bool {
    fs::metadata(path).map(|metadata| metadata.is_dir()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_dir_keeps_source_dirs_visible() {
        let dir = std::env::temp_dir().join(format!("glance-files-hidden-{}", std::process::id()));
        for name in ["build", ".mvn", "dist", "node_modules"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("placeholder.txt"), "x").unwrap();
        }
        let root = fs::canonicalize(&dir).unwrap();

        let entries = list_dir(&root, "").unwrap();
        std::fs::remove_dir_all(&dir).ok();

        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert!(names.contains(&"build"));
        assert!(names.contains(&".mvn"));
        assert!(!names.contains(&"dist"));
        assert!(!names.contains(&"node_modules"));
        assert!(entries.iter().all(|entry| entry.path == entry.name));
    }
}

