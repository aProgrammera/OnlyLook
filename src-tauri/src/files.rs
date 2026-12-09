use crate::lang::language_for_path;
use crate::types::{DirEntry, FileContent};
use std::borrow::Cow;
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
    // 带 BOM 的 UTF-16 文本里到处是 0 字节，但它是文本。
    if buffer.starts_with(&[0xFF, 0xFE]) || buffer.starts_with(&[0xFE, 0xFF]) {
        return false;
    }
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

pub struct Decoded<'a> {
    pub text: Cow<'a, str>,
    pub encoding: &'static str,
}

/// 绝大多数源码是 UTF-8，走零拷贝的快路径。老项目里常见 GBK 的 .java/.properties/.sql，
/// 按 UTF-8 硬解会满屏乱码，所以 UTF-8 解不通时再尝试 UTF-16（带 BOM）、GBK、Windows-1252。
pub fn decode_text(buffer: &[u8]) -> Decoded<'_> {
    if let Some(rest) = buffer.strip_prefix(&[0xFF, 0xFE]) {
        let (text, _) = encoding_rs::UTF_16LE.decode_without_bom_handling(rest);
        return Decoded { text, encoding: "UTF-16 LE" };
    }
    if let Some(rest) = buffer.strip_prefix(&[0xFE, 0xFF]) {
        let (text, _) = encoding_rs::UTF_16BE.decode_without_bom_handling(rest);
        return Decoded { text, encoding: "UTF-16 BE" };
    }
    let (body, label) = match buffer.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(rest) => (rest, "UTF-8 BOM"),
        None => (buffer, "UTF-8"),
    };
    match std::str::from_utf8(body) {
        Ok(text) => {
            return Decoded {
                text: Cow::Borrowed(text),
                encoding: label,
            }
        }
        // 读取被截断时，末尾的多字节字符可能只剩半个，不代表整个文件不是 UTF-8。
        Err(error) if error.error_len().is_none() => {
            if let Ok(text) = std::str::from_utf8(&body[..error.valid_up_to()]) {
                return Decoded {
                    text: Cow::Borrowed(text),
                    encoding: label,
                };
            }
        }
        Err(_) => {}
    }
    if mostly_utf8(body) {
        return Decoded {
            text: String::from_utf8_lossy(body),
            encoding: label,
        };
    }
    if let Some(text) = encoding_rs::GB18030.decode_without_bom_handling_and_without_replacement(body) {
        return Decoded {
            text,
            encoding: "GBK",
        };
    }
    let (text, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(body);
    Decoded {
        text,
        encoding: "Windows-1252",
    }
}

/// 只有零星几个坏字节的 UTF-8 文件仍按 UTF-8 显示；非 ASCII 字节大半都不合法才当作别的编码。
fn mostly_utf8(bytes: &[u8]) -> bool {
    let mut valid_high = 0usize;
    let mut invalid = 0usize;
    for chunk in bytes.utf8_chunks() {
        valid_high += chunk.valid().bytes().filter(|byte| *byte >= 0x80).count();
        invalid += chunk.invalid().len();
    }
    valid_high > invalid
}

pub fn text_from_buffer(buffer: &[u8]) -> String {
    decode_text(buffer).text.into_owned()
}

pub fn list_dir(root: &Path, rel: &str) -> Result<Vec<DirEntry>, String> {
    let dir = safe_join(root, rel)?;
    // safe_join 返回的是规范化后的路径，相对路径也要按规范化后的根来算：
    // 工作区经符号链接打开时（macOS 的 /tmp 就是），entry.path() 和原始 root 前缀对不上。
    let canonical_root = fs::canonicalize(root).map_err(|error| error.to_string())?;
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
            path: relative_path(&canonical_root, &absolute),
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
    let (content, encoding) = if raw.binary {
        (String::new(), "UTF-8")
    } else {
        let decoded = decode_text(&raw.buffer);
        (decoded.text.into_owned(), decoded.encoding)
    };
    Ok(FileContent {
        path: rel.to_string(),
        content,
        encoding: encoding.to_string(),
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

    #[cfg(unix)]
    #[test]
    fn listing_through_a_symlinked_root_keeps_relative_paths() {
        use std::os::unix::fs::symlink;
        let base = std::env::temp_dir().join(format!("glance-symlink-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let real = base.join("real");
        let link = base.join("link");
        std::fs::create_dir_all(real.join("src")).unwrap();
        std::fs::write(real.join("src/a.rs"), "fn a() {}").unwrap();
        symlink(&real, &link).unwrap();

        let top = list_dir(&link, "").unwrap();
        let nested = list_dir(&link, "src").unwrap();
        std::fs::remove_dir_all(&base).ok();

        assert_eq!(top[0].name, "src");
        assert_eq!(top[0].path, "src");
        assert_eq!(nested[0].name, "a.rs");
        assert_eq!(nested[0].path, "src/a.rs");
    }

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

    #[test]
    fn utf8_takes_the_fast_path() {
        let decoded = decode_text("fn main() { /* 中文 */ }".as_bytes());
        assert_eq!(decoded.encoding, "UTF-8");
        assert!(matches!(decoded.text, Cow::Borrowed(_)));
        assert_eq!(decoded.text, "fn main() { /* 中文 */ }");
    }

    #[test]
    fn utf8_bom_is_stripped_and_reported() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("// 注释".as_bytes());
        let decoded = decode_text(&bytes);
        assert_eq!(decoded.encoding, "UTF-8 BOM");
        assert_eq!(decoded.text, "// 注释");
    }

    #[test]
    fn gbk_source_is_decoded_instead_of_garbled() {
        let source = "// 用户登录校验\nString name = \"张三\";\n";
        let (bytes, _, _) = encoding_rs::GBK.encode(source);
        assert!(std::str::from_utf8(&bytes).is_err());
        let decoded = decode_text(&bytes);
        assert_eq!(decoded.encoding, "GBK");
        assert_eq!(decoded.text, source);
    }

    #[test]
    fn utf16_with_bom_is_text_not_binary() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "hello 世界".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert!(!is_binary(&bytes));
        let decoded = decode_text(&bytes);
        assert_eq!(decoded.encoding, "UTF-16 LE");
        assert_eq!(decoded.text, "hello 世界");
    }

    #[test]
    fn truncated_utf8_keeps_the_valid_prefix() {
        let full = "你好世界".as_bytes();
        let decoded = decode_text(&full[..full.len() - 1]);
        assert_eq!(decoded.encoding, "UTF-8");
        assert_eq!(decoded.text, "你好世");
    }

    #[test]
    fn a_stray_bad_byte_does_not_turn_utf8_into_gbk() {
        let mut bytes = "// 这是一个很长的中文注释，用来说明下面的函数\n".as_bytes().to_vec();
        bytes.push(0xFF);
        bytes.extend_from_slice(b"\nfn main() {}\n");
        let decoded = decode_text(&bytes);
        assert_eq!(decoded.encoding, "UTF-8");
        assert!(decoded.text.contains("这是一个很长的中文注释"));
    }

    #[test]
    fn latin1_text_falls_back_to_windows_1252() {
        // 0xE9 后面跟 0x20 在 GBK 里不是合法字符，说明不是 GBK。
        let decoded = decode_text(b"caf\xE9 au lait");
        assert_eq!(decoded.encoding, "Windows-1252");
        assert_eq!(decoded.text, "café au lait");
    }
}

