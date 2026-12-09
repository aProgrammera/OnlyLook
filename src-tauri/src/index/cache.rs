//! 索引落盘：重新打开同一个工作区时，跳过没变文件的重复解析。
//!
//! 只缓存解析结果（[ParsedFile]），内存里的符号表照常重建。格式是带版本号的
//! 紧凑二进制，读的时候对每个长度都做越界检查，坏文件只会让缓存整体作废。

use super::types::{ParsedFile, ParsedImport};
use super::FileRecord;
use crate::types::SymbolInfo;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 改了解析器语义或下面的格式就必须加一，否则旧缓存会喂出过期符号。
/// 发布版本的缓存另外按 CARGO_PKG_VERSION 区分，升级后自然失效。
const CACHE_VERSION: u32 = 2;
const MAGIC: &[u8; 10] = b"GLANCEIDX\0";
/// 缓存只用来省时间，读一个畸形的超大文件不值得把内存撑爆。
const MAX_CACHE_BYTES: u64 = 512 * 1024 * 1024;

pub struct CachedFile {
    pub mtime_ms: f64,
    pub size: u64,
    /// 符号表已经建好，读回时直接装进索引，不再逐字段重新克隆。
    pub symbols: Vec<Arc<SymbolInfo>>,
    /// 只带 imports / relations / calls / language / package，symbols 为空。
    pub parsed: ParsedFile,
}

/// 每个工作区一个缓存文件，文件名按工作区路径散列，内容里再核对一遍路径。
pub fn cache_path(dir: &Path, root: &Path) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in root.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    dir.join(format!("index-{hash:016x}.bin"))
}

/// 每个工作区一份缓存，体量不小；超过一个月没打开的工作区就把它的缓存清掉。
pub fn prune(dir: &Path, keep: &Path) {
    let Some(threshold) = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(30 * 24 * 3600))
    else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("index-") || !(name.ends_with(".bin") || name.ends_with(".tmp")) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .map(|modified| modified < threshold)
            .unwrap_or(true);
        if stale {
            let _ = fs::remove_file(&path);
        }
    }
}

pub fn load(path: &Path, root: &Path) -> Option<HashMap<String, CachedFile>> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_CACHE_BYTES {
        return None;
    }
    let data = fs::read(path).ok()?;
    let mut reader = Reader::new(&data);
    if reader.take(MAGIC.len())? != &MAGIC[..] {
        return None;
    }
    if reader.u32()? != CACHE_VERSION {
        return None;
    }
    if reader.string()? != env!("CARGO_PKG_VERSION") {
        return None;
    }
    if reader.string()? != root.to_string_lossy() {
        return None;
    }
    let mut files = HashMap::new();
    while !reader.done() {
        let (path, file) = read_record(&mut reader)?;
        files.insert(path, file);
    }
    Some(files)
}

pub struct Writer {
    file: BufWriter<File>,
    tmp: PathBuf,
    target: PathBuf,
    failed: bool,
    finished: bool,
}

impl Writer {
    /// 先写临时文件，全部写完再重命名；中途失败或索引被取消都不会留下半截缓存。
    pub fn create(target: &Path, root: &Path) -> Option<Self> {
        let tmp = target.with_extension("tmp");
        let file = File::create(&tmp).ok()?;
        let mut writer = Writer {
            file: BufWriter::with_capacity(1 << 20, file),
            tmp,
            target: target.to_path_buf(),
            failed: false,
            finished: false,
        };
        let mut header = Vec::with_capacity(64);
        header.extend_from_slice(MAGIC);
        put_u32(&mut header, CACHE_VERSION);
        put_str(&mut header, env!("CARGO_PKG_VERSION"));
        put_str(&mut header, &root.to_string_lossy());
        if writer.file.write_all(&header).is_err() {
            writer.failed = true;
        }
        Some(writer)
    }

    pub fn write(&mut self, record: &FileRecord) {
        if self.failed || self.finished {
            return;
        }
        // record 必须还是解析刚结束的形态：insert_record 之后 parsed.symbols 已经清空。
        let mut buffer = Vec::with_capacity(256);
        write_record(&mut buffer, record);
        if self.file.write_all(&buffer).is_err() {
            self.failed = true;
        }
    }

    pub fn finish(mut self) {
        if self.failed || self.file.flush().is_err() {
            return;
        }
        self.finished = fs::rename(&self.tmp, &self.target).is_ok();
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if !self.finished {
            let _ = fs::remove_file(&self.tmp);
        }
    }
}

fn put_varint(buffer: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        buffer.push((value as u8) | 0x80);
        value >>= 7;
    }
    buffer.push(value as u8);
}

fn put_u32(buffer: &mut Vec<u8>, value: u32) {
    put_varint(buffer, u64::from(value));
}

fn put_u64(buffer: &mut Vec<u8>, value: u64) {
    put_varint(buffer, value);
}

fn put_str(buffer: &mut Vec<u8>, value: &str) {
    put_varint(buffer, value.len() as u64);
    buffer.extend_from_slice(value.as_bytes());
}

fn put_opt_str(buffer: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(value) => {
            buffer.push(1);
            put_str(buffer, value);
        }
        None => buffer.push(0),
    }
}

fn write_record(buffer: &mut Vec<u8>, record: &FileRecord) {
    put_str(buffer, &record.path);
    buffer.extend_from_slice(&record.mtime_ms.to_le_bytes());
    put_u64(buffer, record.size);
    let parsed = &record.parsed;
    put_str(buffer, &parsed.language);
    put_opt_str(buffer, parsed.package_name.as_deref());
    put_u32(buffer, parsed.imports.len() as u32);
    for import in &parsed.imports {
        put_str(buffer, &import.name);
        put_str(buffer, &import.from);
        put_opt_str(buffer, import.alias.as_deref());
        buffer.push(import.is_static as u8);
        buffer.push(import.is_namespace as u8);
    }
    put_u32(buffer, parsed.relations.len() as u32);
    for (name, parents) in &parsed.relations {
        put_str(buffer, name);
        put_u32(buffer, parents.len() as u32);
        for parent in parents {
            put_str(buffer, parent);
        }
    }
    put_u32(buffer, parsed.calls.len() as u32);
    for (line, name) in &parsed.calls {
        put_u32(buffer, *line);
        put_str(buffer, name);
    }
    put_u32(buffer, record.symbols.len() as u32);
    for symbol in &record.symbols {
        put_str(buffer, &symbol.name);
        put_str(buffer, symbol.kind);
        put_u32(buffer, symbol.line);
        put_u32(buffer, symbol.column);
        put_u32(buffer, symbol.end_line);
        put_u32(buffer, symbol.end_column);
        put_opt_str(buffer, symbol.container.as_deref());
        put_str(buffer, &symbol.signature);
        put_opt_str(buffer, symbol.doc.as_deref());
        put_u32(buffer, symbol.depth);
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn done(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        if len > self.data.len() - self.pos {
            return None;
        }
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Some(slice)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        let mut shift = 0u32;
        loop {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
            if shift >= 64 {
                return None;
            }
        }
    }

    fn u32(&mut self) -> Option<u32> {
        u32::try_from(self.varint()?).ok()
    }

    fn u64(&mut self) -> Option<u64> {
        self.varint()
    }

    fn f64(&mut self) -> Option<f64> {
        let bytes = self.take(8)?;
        Some(f64::from_le_bytes(bytes.try_into().ok()?))
    }

    fn string(&mut self) -> Option<String> {
        let len = usize::try_from(self.varint()?).ok()?;
        let bytes = self.take(len)?;
        Some(std::str::from_utf8(bytes).ok()?.to_string())
    }

    fn opt_string(&mut self) -> Option<Option<String>> {
        match self.byte()? {
            0 => Some(None),
            1 => Some(Some(self.string()?)),
            _ => None,
        }
    }

    /// 元素个数不能超过剩余字节数：每个元素至少占一个字节，这样坏数据不会触发巨大分配。
    fn count(&mut self) -> Option<usize> {
        let len = usize::try_from(self.varint()?).ok()?;
        if len > self.data.len() - self.pos {
            return None;
        }
        Some(len)
    }
}

fn read_record(reader: &mut Reader) -> Option<(String, CachedFile)> {
    let path = reader.string()?;
    let mtime_ms = reader.f64()?;
    let size = reader.u64()?;
    let language = reader.string()?;
    let package_name = reader.opt_string()?;
    let import_count = reader.count()?;
    let mut imports = Vec::with_capacity(import_count);
    for _ in 0..import_count {
        let name = reader.string()?;
        let from = reader.string()?;
        let alias = reader.opt_string()?;
        let is_static = reader.byte()? == 1;
        let is_namespace = reader.byte()? == 1;
        imports.push(ParsedImport {
            name,
            from,
            alias,
            is_static,
            is_namespace,
        });
    }
    let relation_count = reader.count()?;
    let mut relations = Vec::with_capacity(relation_count);
    for _ in 0..relation_count {
        let name = reader.string()?;
        let parent_count = reader.count()?;
        let mut parents = Vec::with_capacity(parent_count);
        for _ in 0..parent_count {
            parents.push(reader.string()?);
        }
        relations.push((name, parents));
    }
    let call_count = reader.count()?;
    let mut calls = Vec::with_capacity(call_count);
    for _ in 0..call_count {
        calls.push((reader.u32()?, reader.string()?));
    }
    let file: Arc<str> = Arc::from(path.as_str());
    let symbol_count = reader.count()?;
    let mut symbols = Vec::with_capacity(symbol_count);
    for _ in 0..symbol_count {
        symbols.push(Arc::new(SymbolInfo {
            name: reader.string()?,
            kind: crate::types::static_kind(&reader.string()?),
            file: Arc::clone(&file),
            line: reader.u32()?,
            column: reader.u32()?,
            end_line: reader.u32()?,
            end_column: reader.u32()?,
            container: reader.opt_string()?.map(Box::from),
            signature: reader.string()?.into_boxed_str(),
            doc: reader.opt_string()?.map(Box::from),
            language: crate::types::static_language(&language),
            package_name: package_name.as_deref().map(Arc::from),
            depth: reader.u32()?,
        }));
    }
    Some((
        path,
        CachedFile {
            mtime_ms,
            size,
            symbols,
            parsed: ParsedFile {
                language,
                package_name,
                imports,
                symbols: Vec::new(),
                relations,
                calls,
            },
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn sample_record() -> FileRecord {
        FileRecord {
            path: "src/CostService.java".into(),
            mtime_ms: 1_700_000_000_123.0,
            size: 4096,
            parsed: ParsedFile {
                language: "java".into(),
                package_name: Some("com.example.cost".into()),
                imports: vec![ParsedImport {
                    name: "Cost".into(),
                    from: "com.example.Cost".into(),
                    alias: None,
                    is_static: true,
                    is_namespace: false,
                }],
                symbols: Vec::new(),
                relations: vec![("CostService".into(), vec!["BaseService".into()])],
                calls: vec![(13, "mapper.selectById".into())],
            },
            symbols: vec![Arc::new(SymbolInfo {
                name: "calculate".into(),
                kind: "method",
                file: Arc::from("src/CostService.java"),
                line: 12,
                column: 5,
                end_line: 30,
                end_column: 6,
                container: Some("CostService".into()),
                signature: "BigDecimal calculate(Long id)".into(),
                doc: Some("计算成本".into()),
                language: "java",
                package_name: Some("com.example.cost".into()),
                depth: 1,
            })],
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "glance-cache-{}-{}-{}",
            std::process::id(),
            name,
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trip_keeps_every_field() {
        let dir = temp_dir("roundtrip");
        let path = cache_path(&dir, Path::new("/work/app"));
        let record = sample_record();
        {
            let mut writer = Writer::create(&path, Path::new("/work/app")).unwrap();
            writer.write(&record);
            writer.finish();
        }
        let files = load(&path, Path::new("/work/app")).unwrap();
        std::fs::remove_dir_all(&dir).ok();

        let cached = &files[&record.path];
        assert_eq!(cached.mtime_ms, record.mtime_ms);
        assert_eq!(cached.size, record.size);
        assert_eq!(cached.parsed.language, "java");
        assert_eq!(cached.parsed.package_name.as_deref(), Some("com.example.cost"));
        assert!(cached.parsed.imports[0].is_static);
        assert!(cached.parsed.symbols.is_empty());
        let symbol = &cached.symbols[0];
        assert_eq!((symbol.line, symbol.column, symbol.end_line), (12, 5, 30));
        assert_eq!(symbol.doc.as_deref(), Some("计算成本"));
        assert_eq!(cached.parsed.relations[0].1, vec!["BaseService".to_string()]);
        assert_eq!(cached.parsed.calls[0], (13, "mapper.selectById".to_string()));
    }

    #[test]
    fn a_different_workspace_or_version_is_rejected() {
        let dir = temp_dir("reject");
        let path = cache_path(&dir, Path::new("/work/a"));
        {
            let mut writer = Writer::create(&path, Path::new("/work/a")).unwrap();
            writer.write(&sample_record());
            writer.finish();
        }
        assert!(load(&path, Path::new("/work/a")).is_some());
        assert!(load(&path, Path::new("/work/b")).is_none());

        let mut bytes = std::fs::read(&path).unwrap();
        bytes[MAGIC.len()] = 99;
        std::fs::write(&path, &bytes).unwrap();
        assert!(load(&path, Path::new("/work/a")).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn truncated_or_garbage_files_are_ignored() {
        let dir = temp_dir("truncated");
        let path = cache_path(&dir, Path::new("/work/app"));
        {
            let mut writer = Writer::create(&path, Path::new("/work/app")).unwrap();
            writer.write(&sample_record());
            writer.finish();
        }
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() - 5]).unwrap();
        assert!(load(&path, Path::new("/work/app")).is_none());

        std::fs::write(&path, b"not a cache").unwrap();
        assert!(load(&path, Path::new("/work/app")).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_write_leaves_no_temp_file() {
        let dir = temp_dir("temp");
        let path = cache_path(&dir, Path::new("/work/app"));
        let writer = Writer::create(&path, Path::new("/work/app")).unwrap();
        drop(writer);
        assert!(!path.with_extension("tmp").exists());
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}