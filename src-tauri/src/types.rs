use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentWorkspace {
    pub path: String,
    pub name: String,
    pub opened_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppStateData {
    pub recent: Vec<RecentWorkspace>,
    pub last_workspace: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
    pub root: String,
    pub rel_path: String,
    pub name: String,
    pub branch: Option<String>,
    pub detached: bool,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub change_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub path: String,
    pub name: String,
    pub repos: Vec<RepoInfo>,
    /// 打开工作区时顺带算好的 git 状态，前端不用再重复跑一次 `git status`。
    pub statuses: Vec<GitStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapResult {
    pub state: AppStateData,
    pub current: Option<WorkspaceInfo>,
    pub version: String,
    pub initial_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenDroppedResult {
    pub workspace: WorkspaceInfo,
    pub file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ms: f64,
    pub symlink: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    pub path: String,
    pub content: String,
    /// 解码时识别出的源文件编码，如 UTF-8、GBK；界面只做展示。
    pub encoding: String,
    pub size: u64,
    pub mtime_ms: f64,
    pub language: String,
    pub is_binary: bool,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision_label: Option<String>,
}

/// 文件清单直接按切片序列化，避免为了返回给前端再克隆一份几十万条的 Vec。
pub struct FileList(pub std::sync::Arc<Vec<String>>);

impl Serialize for FileList {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(serializer)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub include: String,
    pub exclude: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMatch {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub end_column: u32,
    pub text: String,
    /// text 在整行中的起始位置（UTF-16 单元数）；超长行只截取命中附近的片段。
    pub text_offset: u32,
    pub match_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub matches: Vec<SearchMatch>,
    pub file_count: usize,
    pub truncated: bool,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceResult {
    pub word: String,
    pub matches: Vec<SearchMatch>,
    pub truncated: bool,
}

/// 符号在索引里只存一次；`id` 是前端用的稳定标识，拼出来就行，
/// 不必每个符号再存一份 `路径:行:列:名字` 的字符串副本。
/// 目录里反复出现的短串用静态字符串，其余字段用 Box<str>，每个符号少占约 80 字节。
#[derive(Debug, Clone)]
pub struct SymbolInfo {
    pub name: String,
    pub kind: &'static str,
    /// 同一个文件的符号共用一份路径，避免每个符号各存一份字符串。
    pub file: Arc<str>,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub container: Option<Box<str>>,
    pub signature: Box<str>,
    pub doc: Option<Box<str>>,
    pub language: &'static str,
    pub package_name: Option<Arc<str>>,
    pub depth: u32,
}

/// 解析器产出的 kind 是有限集合；认识的直接借用静态串，不认识的只泄漏一次。
pub fn static_kind(value: &str) -> &'static str {
    match value {
        "class" => "class",
        "interface" => "interface",
        "enum" => "enum",
        "record" => "record",
        "annotation" => "annotation",
        "struct" => "struct",
        "trait" => "trait",
        "type" => "type",
        "component" => "component",
        "object" => "object",
        "module" => "module",
        "function" => "function",
        "procedure" => "procedure",
        "method" => "method",
        "constructor" => "constructor",
        "field" => "field",
        "property" => "property",
        "variable" => "variable",
        "constant" => "constant",
        "enumMember" => "enumMember",
        "statement" => "statement",
        "table" => "table",
        "view" => "view",
        "heading" => "heading",
        "other" => "other",
        _ => Box::leak(value.to_string().into_boxed_str()),
    }
}

/// 语言名同样来自固定表（见 lang.rs），静态化后每个符号省一个堆分配。
pub fn static_language(value: &str) -> &'static str {
    match value {
        "java" => "java",
        "kotlin" => "kotlin",
        "groovy" => "groovy",
        "typescript" => "typescript",
        "javascript" => "javascript",
        "vue" => "vue",
        "svelte" => "svelte",
        "python" => "python",
        "go" => "go",
        "rust" => "rust",
        "c" => "c",
        "cpp" => "cpp",
        "csharp" => "csharp",
        "sql" => "sql",
        "xml" => "xml",
        "markdown" => "markdown",
        "json" => "json",
        "yaml" => "yaml",
        "shellscript" => "shellscript",
        "powershell" => "powershell",
        "css" => "css",
        "scss" => "scss",
        "less" => "less",
        "html" => "html",
        "properties" => "properties",
        "ini" => "ini",
        "toml" => "toml",
        "dockerfile" => "dockerfile",
        "makefile" => "makefile",
        "proto" => "proto",
        "graphql" => "graphql",
        "lua" => "lua",
        "php" => "php",
        "ruby" => "ruby",
        "swift" => "swift",
        "scala" => "scala",
        "diff" => "diff",
        "plaintext" => "plaintext",
        _ => Box::leak(value.to_string().into_boxed_str()),
    }
}

impl SymbolInfo {
    pub fn id(&self) -> String {
        format!("{}:{}:{}:{}", self.file, self.line, self.column, self.name)
    }
}

impl Serialize for SymbolInfo {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("SymbolInfo", 13)?;
        state.serialize_field("id", &self.id())?;
        state.serialize_field("name", &self.name)?;
        state.serialize_field("kind", &self.kind)?;
        state.serialize_field("file", &self.file)?;
        state.serialize_field("line", &self.line)?;
        state.serialize_field("column", &self.column)?;
        state.serialize_field("endLine", &self.end_line)?;
        state.serialize_field("endColumn", &self.end_column)?;
        if let Some(container) = &self.container {
            state.serialize_field("container", container)?;
        }
        state.serialize_field("signature", &self.signature)?;
        if let Some(doc) = &self.doc {
            state.serialize_field("doc", doc)?;
        }
        state.serialize_field("language", &self.language)?;
        if let Some(package_name) = &self.package_name {
            state.serialize_field("packageName", package_name)?;
        }
        state.serialize_field("depth", &self.depth)?;
        state.end()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SymbolLocation {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub preview: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypeHierarchy {
    pub name: String,
    pub supers: Vec<SymbolLocation>,
    pub subs: Vec<SymbolLocation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallHierarchy {
    pub name: String,
    pub callers: Vec<SymbolLocation>,
    pub callees: Vec<SymbolLocation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefinitionRequest {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub word: String,
    pub line_text: String,
    #[serde(default)]
    pub receiver: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoverRange {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoverResult {
    pub contents: Vec<String>,
    pub range: Option<HoverRange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStatus {
    pub phase: String,
    pub files_total: usize,
    pub files_done: usize,
    pub symbols: usize,
    pub truncated: bool,
    pub error: Option<String>,
}

impl Default for IndexStatus {
    fn default() -> Self {
        Self {
            phase: "idle".into(),
            files_total: 0,
            files_done: 0,
            symbols: 0,
            truncated: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRef {
    pub name: String,
    pub r#type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommit {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub author_email: String,
    pub date: String,
    pub subject: String,
    pub refs: Vec<GitRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitChangedFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orig_path: Option<String>,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    pub binary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitDetail {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub author_email: String,
    pub date: String,
    pub subject: String,
    pub refs: Vec<GitRef>,
    pub body: String,
    pub committer: String,
    pub committer_email: String,
    pub committer_date: String,
    pub files: Vec<GitChangedFile>,
    pub insertions: u32,
    pub deletions: u32,
    pub is_merge: bool,
    pub is_root: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orig_path: Option<String>,
    pub index_status: String,
    pub work_status: String,
    pub status: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub root: String,
    pub branch: Option<String>,
    pub detached: bool,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<GitStatusFile>,
    pub staged: Vec<GitStatusFile>,
    pub unstaged: Vec<GitStatusFile>,
    pub untracked: Vec<GitStatusFile>,
    pub conflicted: Vec<GitStatusFile>,
    pub clean: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitBranch {
    pub name: String,
    pub full_name: String,
    pub remote: bool,
    pub current: bool,
    pub upstream: Option<String>,
    pub date: String,
    pub subject: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitTag {
    pub name: String,
    pub hash: String,
    pub date: String,
    pub subject: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDiff {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orig_path: Option<String>,
    pub old_content: String,
    pub new_content: String,
    pub language: String,
    pub binary: bool,
    pub truncated: bool,
    pub additions: u32,
    pub deletions: u32,
    pub status: String,
    pub old_label: String,
    pub new_label: String,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitBlameLine {
    pub line: u32,
    pub hash: String,
    pub short_hash: String,
    pub author: String,
    pub author_email: String,
    pub date: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitLogOptions {
    pub repo_root: String,
    pub scope: Option<String>,
    pub all: bool,
    pub skip: usize,
    pub limit: usize,
    pub search: String,
    pub file: Option<String>,
    /// 只查看某一段的历史：`git log -L <line>,<end>:<file>`。
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub end_line: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitLogResult {
    pub commits: Vec<GitCommit>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChangeEvent {
    pub paths: Vec<String>,
    pub git_roots: Vec<String>,
    pub tree_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCommand {
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_info_serializes_the_contract_the_frontend_expects() {
        let symbol = SymbolInfo {
            name: "calculate".into(),
            kind: "method",
            file: "src/Cost.java".into(),
            line: 12,
            column: 5,
            end_line: 30,
            end_column: 6,
            container: Some("CostService".into()),
            signature: "BigDecimal calculate(Long id)".into(),
            doc: None,
            language: "java",
            package_name: None,
            depth: 1,
        };
        let value = serde_json::to_value(&symbol).unwrap();
        assert_eq!(value["id"], "src/Cost.java:12:5:calculate");
        assert_eq!(value["endLine"], 30);
        assert_eq!(value["endColumn"], 6);
        assert_eq!(value["container"], "CostService");
        assert!(value.get("doc").is_none());
        assert!(value.get("packageName").is_none());
        assert_eq!(value["language"], "java");
    }
}
