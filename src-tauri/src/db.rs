use crate::state::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::Manager;

const MAX_ROWS: usize = 5000;
const HELPER_SOURCE: &str = include_str!("../db_helper.py");

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbConnection {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub database: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbTable {
    pub name: String,
    pub kind: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
}

#[derive(Deserialize)]
struct HelperQueryResult {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    elapsed_ms: u64,
    truncated: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbForeignKey {
    pub column: String,
    pub ref_table: String,
    pub ref_column: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbQueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub elapsed_ms: u64,
    pub truncated: bool,
    pub ordered: bool,
}

struct HelperProc {
    child: Child,
    python: PathBuf,
    stdin: Arc<Mutex<ChildStdin>>,
    stdout: BufReader<ChildStdout>,
}

impl Drop for HelperProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct DbState {
    helper: Mutex<Option<HelperProc>>,
    /// 取消通道：共享 stdin，不经过 helper 大锁，查询进行中也能写入 cancel。
    helper_stdin: Mutex<Option<Arc<Mutex<ChildStdin>>>>,
    connected: Mutex<HashSet<String>>,
    /// 已解析过的解释器：数据库类型 -> python3 路径
    python: Mutex<Option<(String, PathBuf)>>,
    /// 连接和表 -> 主键列。空列表表示这张表没有可用主键。
    primary_keys: Mutex<HashMap<String, Vec<String>>>,
    /// 连接和表 -> 外键。点单元格时用来跳到被引用的行。
    foreign_keys: Mutex<HashMap<String, Vec<DbForeignKey>>>,
    next_id: AtomicU64,
}

impl DbState {
    pub fn new() -> Self {
        Self {
            helper: Mutex::new(None),
            helper_stdin: Mutex::new(None),
            connected: Mutex::new(HashSet::new()),
            python: Mutex::new(None),
            primary_keys: Mutex::new(HashMap::new()),
            foreign_keys: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn is_connected(&self, id: &str) -> bool {
        self.connected.lock().unwrap().contains(id)
    }

    pub fn mark_connected(&self, id: &str) {
        self.connected.lock().unwrap().insert(id.to_string());
    }

    pub fn mark_disconnected(&self, id: &str) {
        self.connected.lock().unwrap().remove(id);
    }

    fn install_helper(&self, guard: &mut Option<HelperProc>, helper: HelperProc) {
        *self.helper_stdin.lock().unwrap() = Some(helper.stdin.clone());
        *guard = Some(helper);
    }

    fn clear_helper(&self, guard: &mut Option<HelperProc>) {
        *self.helper_stdin.lock().unwrap() = None;
        *guard = None;
    }
}

fn helper_script(data_dir: &PathBuf) -> Result<PathBuf, String> {
    let path = data_dir.join("db_helper.py");
    let current = fs::read_to_string(&path).unwrap_or_default();
    if current != HELPER_SOURCE {
        fs::write(&path, HELPER_SOURCE).map_err(|e| format!("写入助手脚本失败：{e}"))?;
    }
    Ok(path)
}

fn spawn_helper(data_dir: &PathBuf, python: &Path) -> Result<HelperProc, String> {
    let script = helper_script(data_dir)?;
    // 图形界面从 Finder 启动时 PATH 里只有 /usr/bin，因此这里用解析出的绝对路径。
    let stderr = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("db_helper.log"))
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    let mut command = Command::new(python);
    crate::process::quiet(&mut command);
    let mut child = command
        .arg(&script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(stderr)
        .spawn()
        .map_err(|e| format!("启动数据库助手失败（{}）：{e}", python.display()))?;
    let stdin = child.stdin.take().ok_or("无法打开助手 stdin")?;
    let stdout = child
        .stdout
        .take()
        .map(BufReader::new)
        .ok_or("无法打开助手 stdout")?;
    Ok(HelperProc {
        child,
        python: python.to_path_buf(),
        stdin: Arc::new(Mutex::new(stdin)),
        stdout,
    })
}

fn driver_module(kind: &str) -> &'static str {
    if kind == "oracle" {
        "oracledb"
    } else {
        "pymysql"
    }
}

/// 按优先级列出可能装有数据库驱动的 python3。
fn python_candidates() -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = Vec::new();
    if let Ok(custom) = std::env::var("GLANCE_PYTHON") {
        if !custom.trim().is_empty() {
            list.push(PathBuf::from(custom.trim()));
        }
    }
    if cfg!(windows) {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let root = PathBuf::from(local).join("Programs").join("Python");
            if let Ok(entries) = std::fs::read_dir(&root) {
                let mut installs: Vec<PathBuf> = entries
                    .flatten()
                    .map(|entry| entry.path().join("python.exe"))
                    .filter(|path| path.is_file())
                    .collect();
                installs.sort();
                installs.reverse();
                list.extend(installs);
            }
        }
        list.push(PathBuf::from("python"));
        list.push(PathBuf::from("python3"));
    } else {
        for path in [
            "/opt/homebrew/bin/python3",
            "/usr/local/bin/python3",
            "/Library/Frameworks/Python.framework/Versions/Current/bin/python3",
        ] {
            list.push(PathBuf::from(path));
        }
        if let Ok(home) = std::env::var("HOME") {
            for suffix in [".local/bin/python3", ".pyenv/shims/python3"] {
                list.push(Path::new(&home).join(suffix));
            }
        }
        list.push(PathBuf::from("/usr/bin/python3"));
        list.push(PathBuf::from("python3"));
    }
    list
}

fn python_has_driver(python: &Path, module: &str) -> bool {
    let mut command = Command::new(python);
    crate::process::quiet(&mut command);
    command
        .arg("-c")
        .arg(format!("import {module}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn resolve_python(state: &AppState, kind: &str) -> PathBuf {
    let module = driver_module(kind);
    let mut cache = state.db.python.lock().unwrap();
    if let Some((cached_kind, python)) = cache.as_ref() {
        if cached_kind == kind {
            return python.clone();
        }
    }

    let mut fallback: Option<PathBuf> = None;
    for candidate in python_candidates() {
        let on_path = candidate.components().count() == 1;
        if !on_path && !candidate.is_file() {
            continue;
        }
        if python_has_driver(&candidate, module) {
            *cache = Some((kind.to_string(), candidate.clone()));
            return candidate;
        }
        if fallback.is_none() {
            fallback = Some(candidate);
        }
    }

    // 没找到装驱动的解释器：仍然用可用的那个启动，让助手返回明确的缺驱动错误。
    let python = fallback.unwrap_or_else(|| PathBuf::from("python3"));
    *cache = Some((kind.to_string(), python.clone()));
    python
}

fn roundtrip(helper: &mut HelperProc, request: &Value) -> Result<Value, String> {
    let id = request.get("id").and_then(Value::as_u64);
    let mut line = serde_json::to_string(request).map_err(|e| e.to_string())?;
    line.push('\n');
    {
        let mut stdin = helper.stdin.lock().unwrap();
        stdin
            .write_all(line.as_bytes())
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("写入助手失败：{e}"))?;
    }
    loop {
        let mut buf = String::new();
        if helper
            .stdout
            .read_line(&mut buf)
            .map_err(|e| format!("读取助手响应失败：{e}"))?
            == 0
        {
            return Err("数据库助手已退出".to_string());
        }
        let resp: Value =
            serde_json::from_str(&buf).map_err(|e| format!("助手响应解析失败：{e}"))?;
        // cancel 的回执可能先于查询结果到达，按 id 跳过不属于自己的响应。
        if id.is_some() && resp.get("id").and_then(Value::as_u64) != id {
            continue;
        }
        return Ok(resp);
    }
}

fn call_helper(state: &AppState, mut request: Value) -> Result<Value, String> {
    let kind = request
        .get("conn")
        .and_then(|conn| conn.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut guard = state.db.helper.lock().unwrap();
    request["id"] = json!(state.db.next_id.fetch_add(1, Ordering::Relaxed));
    let python = resolve_python(state, &kind);
    // 解释器变了（例如先连 Oracle 再连 MySQL 需要不同驱动）就重启助手。
    if guard.as_ref().is_some_and(|helper| helper.python != python) {
        state.db.clear_helper(&mut guard);
    }
    if guard.is_none() {
        let helper = spawn_helper(&state.data_dir, &python)?;
        state.db.install_helper(&mut guard, helper);
    }
    match roundtrip(guard.as_mut().unwrap(), &request) {
        Ok(resp) => Ok(resp),
        Err(first) => {
            state.db.clear_helper(&mut guard);
            let helper =
                spawn_helper(&state.data_dir, &python).map_err(|_| first.clone())?;
            state.db.install_helper(&mut guard, helper);
            roundtrip(guard.as_mut().unwrap(), &request)
        }
    }
}

fn connections_path(data_dir: &PathBuf) -> PathBuf {
    data_dir.join("connections.json")
}

fn load_connections(data_dir: &PathBuf) -> Vec<DbConnection> {
    fs::read_to_string(connections_path(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<DbConnection>>(&raw).ok())
        .unwrap_or_default()
}

fn store_connections(data_dir: &PathBuf, connections: &[DbConnection]) -> Result<(), String> {
    let raw = serde_json::to_string_pretty(connections).map_err(|e| e.to_string())?;
    let path = connections_path(data_dir);
    let tmp = data_dir.join("connections.json.tmp");
    fs::write(&tmp, raw).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

fn find_connection(data_dir: &PathBuf, id: &str) -> Result<DbConnection, String> {
    load_connections(data_dir)
        .into_iter()
        .find(|conn| conn.id == id)
        .ok_or_else(|| "连接不存在，可能已被删除".to_string())
}

fn secrets_path(data_dir: &PathBuf) -> PathBuf {
    data_dir.join("secrets.json")
}

fn load_secrets(data_dir: &PathBuf) -> HashMap<String, String> {
    fs::read_to_string(secrets_path(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn store_secrets(data_dir: &PathBuf, secrets: &HashMap<String, String>) -> Result<(), String> {
    let raw = serde_json::to_string_pretty(secrets).map_err(|e| e.to_string())?;
    let path = secrets_path(data_dir);
    let tmp = data_dir.join("secrets.json.tmp");
    fs::write(&tmp, raw).map_err(|e| format!("写入密码文件失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path).map_err(|e| format!("写入密码文件失败：{e}"))
}

/// 密码保存在应用数据目录的 secrets.json（0600 权限），不再走系统钥匙串，
/// 这样每次启动不会弹“输入登录密码 / 允许访问钥匙串”的对话框。
fn get_password(data_dir: &PathBuf, id: &str) -> Result<Option<String>, String> {
    Ok(load_secrets(data_dir)
        .remove(id)
        .filter(|password| !password.is_empty()))
}

fn set_password(data_dir: &PathBuf, id: &str, password: Option<&str>) -> Result<(), String> {
    let mut secrets = load_secrets(data_dir);
    match password {
        Some(value) if !value.is_empty() => {
            secrets.insert(id.to_string(), value.to_string());
        }
        _ => {
            secrets.remove(id);
        }
    }
    store_secrets(data_dir, &secrets)
}

fn ensure_password(conn: &DbConnection, password: &Option<String>) -> Result<(), String> {
    if conn.kind == "oracle" && password.as_deref().unwrap_or_default().is_empty() {
        return Err("需要密码".to_string());
    }
    Ok(())
}

/// 把注释与字符串/引号标识符的内容替换为空格，只留下可执行代码的"骨架"。
/// MySQL 的 /*! 版本注释会被真正执行，因此保留其内容；其余注释整体抹掉。
fn mask_sql(sql: &str, kind: &str) -> String {
    let mysql = kind == "mysql";
    let chars: Vec<char> = sql.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        // MySQL 要求 -- 后跟空白才是注释；Oracle 无此限制。
        if c == '-'
            && next == Some('-')
            && (!mysql || chars.get(i + 2).is_none_or(|ch| ch.is_whitespace()))
        {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if mysql && c == '#' {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if c == '/' && next == Some('*') {
            let executable = mysql && chars.get(i + 2) == Some(&'!');
            out.push(' ');
            out.push(' ');
            i += 2;
            if executable {
                out.push(' ');
                i += 1;
            }
            while i < chars.len() {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    out.push(' ');
                    out.push(' ');
                    i += 2;
                    break;
                }
                out.push(if executable { chars[i] } else { ' ' });
                i += 1;
            }
            continue;
        }
        if c == '\'' || c == '"' || (mysql && c == '`') {
            let quote = c;
            out.push(' ');
            i += 1;
            while i < chars.len() {
                // 反斜杠转义只在 MySQL 的字符串里成立；Oracle 中反斜杠是普通字符。
                if mysql && quote != '`' && chars[i] == '\\' {
                    out.push(' ');
                    i += 1;
                    if i < chars.len() {
                        out.push(' ');
                        i += 1;
                    }
                    continue;
                }
                if chars[i] == quote {
                    if chars.get(i + 1) == Some(&quote) {
                        out.push(' ');
                        out.push(' ');
                        i += 2;
                        continue;
                    }
                    out.push(' ');
                    i += 1;
                    break;
                }
                out.push(' ');
                i += 1;
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out.into_iter().collect()
}

fn ensure_readonly(sql: &str, kind: &str) -> Result<(), String> {
    let masked = mask_sql(sql, kind);
    // 括号开头的 (SELECT ...) 也是查询。
    let rest = masked.trim_start_matches(|c: char| c == '(' || c.is_whitespace());
    let keyword = rest
        .split(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    const ALLOWED: &[&str] = &[
        "select", "with", "show", "describe", "desc", "explain", "pragma", "values", "table",
    ];
    if !ALLOWED.contains(&keyword.as_str()) {
        return Err("只允许执行查询语句（SELECT / SHOW / EXPLAIN 等）".to_string());
    }
    let body = rest.trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    if body.contains(';') {
        return Err("一次只能执行一条查询语句".to_string());
    }
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let lowered = format!(" {} ", collapsed.to_ascii_lowercase());
    for banned in [
        " into outfile",
        " into dumpfile",
        " for update",
        " for share",
        " lock in share mode",
    ] {
        if lowered.contains(banned) {
            return Err("只允许执行纯查询，不能导出文件或加锁".to_string());
        }
    }
    let tokens: Vec<String> = collapsed
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
        .filter(|token| !token.is_empty())
        .map(|token| token.to_ascii_lowercase())
        .collect();
    // WITH 后面可以跟 UPDATE/DELETE（MySQL 8），EXPLAIN ANALYZE 会真正执行语句，
    // 这两种形态必须额外检查夹带的写动词。普通 EXPLAIN / SHOW CREATE 不受影响。
    let analyze = tokens.iter().any(|token| token == "analyze");
    let scan_verbs = keyword == "with"
        || (matches!(keyword.as_str(), "explain" | "desc" | "describe") && analyze);
    if scan_verbs {
        const WRITE_VERBS: &[&str] = &[
            "insert", "update", "delete", "merge", "create", "alter", "drop", "truncate",
            "grant", "revoke", "call",
        ];
        for (index, token) in tokens.iter().enumerate() {
            let write = WRITE_VERBS.contains(&token.as_str())
                || (token == "replace"
                    && tokens.get(index + 1).map(String::as_str) == Some("into"));
            if write {
                return Err("只允许执行纯查询，WITH / EXPLAIN ANALYZE 不能夹带写操作".to_string());
            }
        }
    }
    // Oracle 的 EXPLAIN PLAN 会往计划表插行，不是纯查询。
    if kind == "oracle" && keyword == "explain" {
        return Err("EXPLAIN PLAN 会写入计划表，不属于纯查询".to_string());
    }
    Ok(())
}

fn is_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'
}

fn word_at(chars: &[char], index: usize, word: &str) -> bool {
    if index > 0 && is_word(chars[index - 1]) {
        return false;
    }
    let letters: Vec<char> = word.chars().collect();
    if index + letters.len() > chars.len() {
        return false;
    }
    if !chars[index..index + letters.len()]
        .iter()
        .zip(&letters)
        .all(|(got, expected)| got.eq_ignore_ascii_case(expected))
    {
        return false;
    }
    let end = index + letters.len();
    end == chars.len() || !is_word(chars[end])
}

/// 只看最外层。子查询里的 ORDER BY 保不住外层翻页的顺序。
fn has_top_level_order_by(sql: &str, kind: &str) -> bool {
    let masked: Vec<char> = mask_sql(sql, kind).chars().collect();
    let mut depth = 0isize;
    let mut index = 0;
    while index < masked.len() {
        match masked[index] {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0 && word_at(&masked, index, "order") => {
                let mut next = index + "order".len();
                while next < masked.len() && masked[next].is_whitespace() {
                    next += 1;
                }
                if word_at(&masked, next, "by") {
                    return true;
                }
            }
            _ => {}
        }
        index += 1;
    }
    false
}

fn has_top_level_limit(sql: &str, kind: &str) -> bool {
    let masked: Vec<char> = mask_sql(sql, kind).chars().collect();
    let mut depth = 0isize;
    let mut index = 0;
    while index < masked.len() {
        match masked[index] {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0 && word_at(&masked, index, "limit") => return true,
            _ => {}
        }
        index += 1;
    }
    false
}

fn pageable(sql: &str, kind: &str) -> bool {
    let masked = mask_sql(sql, kind);
    let rest = masked.trim_start_matches(|c: char| c == '(' || c.is_whitespace());
    let keyword = rest
        .split(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(keyword.as_str(), "select" | "with")
}

/// MySQL 允许的最大 LIMIT。子查询没有 LIMIT 时，优化器可以丢掉里面的 ORDER BY。
const MYSQL_KEEP_ORDER: &str = "18446744073709551615";

fn wrap_page(kind: &str, sql: &str, fetch: usize, offset: usize) -> String {
    let body = sql.trim().trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    if kind == "oracle" {
        format!("SELECT * FROM ({body}) glance_page OFFSET {offset} ROWS FETCH NEXT {fetch} ROWS ONLY")
    } else {
        // 换行再接 LIMIT，避免语句末尾的 -- 注释把 LIMIT 吃掉。
        let inner = if has_top_level_order_by(body, kind) && !has_top_level_limit(body, kind) {
            format!("{body}\nLIMIT {MYSQL_KEEP_ORDER}")
        } else {
            body.to_string()
        };
        format!("SELECT * FROM ({inner}) AS glance_page LIMIT {fetch} OFFSET {offset}")
    }
}

/// 先检查用户自己的语句，再包分页。检查包装后的 SELECT 会放过里面的写操作。
fn prepare_query(sql: &str, kind: &str, limit: usize, offset: usize) -> Result<String, String> {
    ensure_readonly(sql, kind)?;
    if pageable(sql, kind) {
        return Ok(wrap_page(kind, sql, limit + 1, offset));
    }
    if offset == 0 {
        return Ok(sql.to_string());
    }
    Err("这条语句不能翻页".into())
}

fn quote_ident(kind: &str, name: &str) -> Result<String, String> {
    if name.is_empty() || name.contains('\0') || name.len() > 256 {
        return Err("表名不合法".to_string());
    }
    let mut parts = Vec::new();
    for part in name.split('.') {
        if part.is_empty() {
            return Err("表名不合法".to_string());
        }
        parts.push(match kind {
            "mysql" => format!("`{}`", part.replace('`', "``")),
            _ => format!("\"{}\"", part.replace('"', "\"\"")),
        });
    }
    Ok(parts.join("."))
}

fn quote_column(kind: &str, name: &str) -> Result<String, String> {
    if name.is_empty() || name.contains('\0') || name.len() > 256 {
        return Err("列名不合法".to_string());
    }
    Ok(match kind {
        "mysql" => format!("`{}`", name.replace('`', "``")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    })
}

fn table_rows_sql(
    kind: &str,
    table: &str,
    limit: usize,
    offset: usize,
    order: &[String],
) -> Result<String, String> {
    let ident = quote_ident(kind, table)?;
    Ok(match kind {
        "mysql" => {
            let mut quoted = Vec::new();
            for column in order {
                quoted.push(quote_column(kind, column)?);
            }
            let order_sql = if quoted.is_empty() {
                String::new()
            } else {
                format!(" ORDER BY {}", quoted.join(", "))
            };
            format!("SELECT * FROM {ident}{order_sql} LIMIT {limit} OFFSET {offset}")
        }
        // ROWID 顺序在表重组前不变，翻页不会前后串行。
        _ => format!(
            "SELECT * FROM {ident} ORDER BY ROWID OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY"
        ),
    })
}

fn primary_key_sql(table: &str) -> Result<String, String> {
    let ident = quote_ident("mysql", table)?;
    Ok(format!("SHOW KEYS FROM {ident} WHERE Key_name = 'PRIMARY'"))
}

fn index_columns(result: &DbQueryResult) -> Vec<String> {
    let name_at = result
        .columns
        .iter()
        .position(|column| column.eq_ignore_ascii_case("Column_name"));
    let seq_at = result
        .columns
        .iter()
        .position(|column| column.eq_ignore_ascii_case("Seq_in_index"));
    let Some(name_at) = name_at else {
        return Vec::new();
    };
    let mut keys: Vec<(u64, String)> = result
        .rows
        .iter()
        .filter_map(|row| {
            let name = match row.get(name_at)? {
                Value::String(text) => text.clone(),
                Value::Number(number) => number.to_string(),
                _ => return None,
            };
            if name.is_empty() {
                return None;
            }
            let seq = seq_at
                .and_then(|index| row.get(index))
                .map(|value| match value {
                    Value::Number(number) => number.as_u64().unwrap_or(0),
                    Value::String(text) => text.parse().unwrap_or(0),
                    _ => 0,
                })
                .unwrap_or(0);
            Some((seq, name))
        })
        .collect();
    keys.sort_by_key(|item| item.0);
    keys.into_iter().map(|(_, name)| name).collect()
}

fn cached_primary_key(state: &AppState, id: &str, table: &str) -> Option<Vec<String>> {
    state
        .db
        .primary_keys
        .lock()
        .unwrap()
        .get(&format!("{id}\0{table}"))
        .cloned()
}

fn store_primary_key(state: &AppState, id: &str, table: &str, columns: Vec<String>) {
    state
        .db
        .primary_keys
        .lock()
        .unwrap()
        .insert(format!("{id}\0{table}"), columns);
}

fn plain_table(table: &str) -> Result<(), String> {
    if table.is_empty() || table.len() > 256 || table.contains('\0') || table.contains('\'') {
        return Err("表名不合法".to_string());
    }
    let valid = table.split('.').all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$' || ch == '#')
    });
    if !valid {
        return Err("表名不合法".to_string());
    }
    Ok(())
}

fn foreign_keys_sql(kind: &str, table: &str) -> Result<String, String> {
    plain_table(table)?;
    let (schema, name) = match table.rsplit_once('.') {
        Some((schema, name)) => (format!("'{}'", schema.replace('\'', "''")), name),
        None => ("DATABASE()".to_string(), table),
    };
    let literal = name.replace('\'', "''");
    Ok(match kind {
        "mysql" => format!(
            "SELECT column_name, referenced_table_name, referenced_column_name \
             FROM information_schema.key_column_usage \
             WHERE table_schema = {schema} AND table_name = '{literal}' \
             AND referenced_table_name IS NOT NULL"
        ),
        "oracle" => format!(
            "SELECT a.column_name, c_pk.table_name, b.column_name \
             FROM user_cons_columns a \
             JOIN user_constraints c ON a.constraint_name = c.constraint_name \
             JOIN user_constraints c_pk ON c.r_constraint_name = c_pk.constraint_name \
             JOIN user_cons_columns b ON b.constraint_name = c_pk.constraint_name AND b.position = a.position \
             WHERE c.constraint_type = 'R' AND c.table_name = '{}'",
            literal.to_uppercase()
        ),
        _ => return Err("不支持的数据库类型".to_string()),
    })
}

fn sql_literal(value: &str) -> Result<String, String> {
    if value.is_empty() || value.len() > 200 || value.contains('\0') || value.contains('\n') {
        return Err("这个值不能用来跳转".to_string());
    }
    let numeric = value.chars().all(|ch| ch.is_ascii_digit())
        || (value.starts_with('-')
            && value.len() > 1
            && value[1..].chars().all(|ch| ch.is_ascii_digit()));
    if numeric {
        return Ok(value.to_string());
    }
    Ok(format!("'{}'", value.replace('\'', "''")))
}

fn follow_sql(kind: &str, table: &str, column: &str, value: &str) -> Result<String, String> {
    let table = quote_ident(kind, table)?;
    let column = quote_column(kind, column)?;
    let literal = sql_literal(value)?;
    Ok(format!("SELECT * FROM {table} WHERE {column} = {literal}"))
}

fn columns_sql(kind: &str, table: &str) -> Result<String, String> {
    if table.is_empty() || table.len() > 256 || table.contains('\0') {
        return Err("表名不合法".to_string());
    }
    // 只接受普通标识符，避免把用户输入拼进 SQL 时引入其它语法。
    let valid = table
        .split('.')
        .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$' || ch == '#'));
    if !valid {
        return Err("表名不合法".to_string());
    }
    let literal = table.replace('\'', "''");
    Ok(match kind {
        "mysql" => format!(
            "SELECT column_name, column_type, is_nullable FROM information_schema.columns \
             WHERE table_schema = DATABASE() AND table_name = '{literal}' ORDER BY ordinal_position"
        ),
        "oracle" => format!(
            "SELECT column_name, data_type, nullable FROM user_tab_columns \
             WHERE table_name = '{literal}' ORDER BY column_id"
        ),
        _ => return Err("不支持的数据库类型".to_string()),
    })
}

fn tables_sql(kind: &str) -> Result<&'static str, String> {
    match kind {
        "mysql" => Ok(
            "SELECT table_name, table_type FROM information_schema.tables \
             WHERE table_schema = DATABASE() ORDER BY table_name",
        ),
        "oracle" => Ok(
            "SELECT NAME, KIND FROM (SELECT TABLE_NAME AS NAME, 'table' AS KIND FROM USER_TABLES \
             UNION ALL SELECT VIEW_NAME AS NAME, 'view' AS KIND FROM USER_VIEWS) ORDER BY NAME",
        ),
        _ => Err("不支持的数据库类型".to_string()),
    }
}

fn ping_sql(kind: &str) -> &'static str {
    match kind {
        "oracle" => "SELECT 1 FROM DUAL",
        _ => "SELECT 1",
    }
}

fn conn_payload(conn: &DbConnection, password: Option<String>) -> Value {
    json!({
        "kind": conn.kind,
        "host": conn.host,
        "port": conn.port,
        "user": conn.user,
        "password": password.unwrap_or_default(),
        "database": conn.database,
        "service": conn.database,
    })
}

fn run_sql(
    state: &AppState,
    key: &str,
    conn: &DbConnection,
    password: Option<String>,
    sql: &str,
    limit: usize,
) -> Result<DbQueryResult, String> {
    let resp = call_helper(
        state,
        json!({
            "op": "query",
            "key": key,
            "conn": conn_payload(conn, password),
            "sql": sql,
            "limit": limit,
        }),
    )?;
    if resp.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(resp
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("查询失败")
            .to_string());
    }
    let result: HelperQueryResult =
        serde_json::from_value(resp).map_err(|e| format!("结果解析失败：{e}"))?;
    Ok(DbQueryResult {
        columns: result.columns,
        rows: result.rows,
        elapsed_ms: result.elapsed_ms,
        truncated: result.truncated,
        ordered: false,
    })
}

fn close_conn(state: &AppState, key: &str) {
    let mut guard = state.db.helper.lock().unwrap();
    if let Some(helper) = guard.as_mut() {
        let id = state.db.next_id.fetch_add(1, Ordering::Relaxed);
        let _ = roundtrip(helper, &json!({"id": id, "op": "close", "key": key}));
    }
}

fn session_conn(state: &AppState, id: &str) -> Result<(DbConnection, Option<String>), String> {
    if !state.db.is_connected(id) {
        return Err("尚未连接，请先连接".to_string());
    }
    let conn = find_connection(&state.data_dir, id)?;
    let password = get_password(&state.data_dir, id)?;
    ensure_password(&conn, &password)?;
    Ok((conn, password))
}

/// 数据库命令都可能阻塞（网络、钥匙串、子进程），统一放到阻塞线程池，
/// 避免卡住 Tauri 主线程导致整个界面无响应。
async fn blocking<T, F>(app: tauri::AppHandle, task: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        task(state.inner())
    })
    .await
    .map_err(|error| format!("数据库任务中断：{error}"))?
}

#[tauri::command]
pub async fn db_list_connections(app: tauri::AppHandle) -> Result<Vec<DbConnection>, String> {
    blocking(app, move |state| Ok(load_connections(&state.data_dir))).await
}

#[tauri::command]
pub async fn db_save_connection(
    app: tauri::AppHandle,
    mut conn: DbConnection,
    password: Option<String>,
) -> Result<DbConnection, String> {
    blocking(app, move |state| {
        conn.name = conn.name.trim().to_string();
        if conn.name.is_empty() {
            conn.name = format!("{}@{}:{}", conn.user, conn.host, conn.port);
        }
        if conn.id.is_empty() {
            conn.id = format!(
                "c{:x}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
        }
        let mut connections = load_connections(&state.data_dir);
        connections.retain(|item| item.id != conn.id);
        connections.push(conn.clone());
        store_connections(&state.data_dir, &connections)?;
        if let Some(password) = password {
            set_password(&state.data_dir, &conn.id, Some(password.as_str()))?;
        }
        Ok(conn)
    })
    .await
}

#[tauri::command]
pub async fn db_delete_connection(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |state| {
        let mut connections = load_connections(&state.data_dir);
        connections.retain(|item| item.id != id);
        store_connections(&state.data_dir, &connections)?;
        let _ = set_password(&state.data_dir, &id, None);
        close_conn(state, &id);
        state.db.mark_disconnected(&id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn db_connect(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |state| {
        let conn = find_connection(&state.data_dir, &id)?;
        let password = get_password(&state.data_dir, &id)?;
        ensure_password(&conn, &password)?;
        run_sql(state, &id, &conn, password, ping_sql(&conn.kind), 1)?;
        state.db.mark_connected(&id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn db_disconnect(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |state| {
        close_conn(state, &id);
        state.db.mark_disconnected(&id);
        Ok(())
    })
    .await
}

/// 取消进行中的查询：只写 stdin，不抢 helper 大锁（查询正持有它）。
/// 回执由正在等待的 roundtrip 按 id 跳过；查询本身会以“被中断”错误返回。
#[tauri::command]
pub async fn db_cancel(app: tauri::AppHandle, id: String) -> Result<(), String> {
    blocking(app, move |state| {
        let stdin = state.db.helper_stdin.lock().unwrap().clone();
        let Some(stdin) = stdin else {
            return Ok(());
        };
        let rid = state.db.next_id.fetch_add(1, Ordering::Relaxed);
        let mut line =
            serde_json::to_string(&json!({"id": rid, "op": "cancel", "key": id}))
                .map_err(|e| e.to_string())?;
        line.push('\n');
        let mut guard = stdin.lock().unwrap();
        let _ = guard.write_all(line.as_bytes()).and_then(|_| guard.flush());
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn db_test_connection(
    app: tauri::AppHandle,
    conn: DbConnection,
    password: Option<String>,
) -> Result<String, String> {
    blocking(app, move |state| {
        let key = format!("test:{}", conn.id);
        let password = match password {
            Some(value) if !value.is_empty() => Some(value),
            _ => get_password(&state.data_dir, &conn.id).unwrap_or(None),
        };
        let result = run_sql(state, &key, &conn, password, ping_sql(&conn.kind), 1);
        close_conn(state, &key);
        result?;
        Ok("连接成功".to_string())
    })
    .await
}

#[tauri::command]
pub async fn db_list_tables(app: tauri::AppHandle, id: String) -> Result<Vec<DbTable>, String> {
    blocking(app, move |state| {
        let (conn, password) = session_conn(state, &id)?;
        let result = run_sql(state, &id, &conn, password, tables_sql(&conn.kind)?, MAX_ROWS)?;
        Ok(result
            .rows
            .iter()
            .map(|row| {
                let name = row.first().and_then(Value::as_str).unwrap_or_default();
                let raw_kind = row.get(1).and_then(Value::as_str).unwrap_or("");
                DbTable {
                    name: name.to_string(),
                    kind: if raw_kind.to_uppercase().contains("VIEW") {
                        "view".to_string()
                    } else {
                        "table".to_string()
                    },
                }
            })
            .filter(|table| !table.name.is_empty())
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn db_columns(
    app: tauri::AppHandle,
    id: String,
    table: String,
) -> Result<Vec<DbColumn>, String> {
    blocking(app, move |state| {
        let (conn, password) = session_conn(state, &id)?;
        let sql = columns_sql(&conn.kind, &table)?;
        let result = run_sql(state, &id, &conn, password, &sql, MAX_ROWS)?;
        Ok(result
            .rows
            .iter()
            .map(|row| {
                let name = row.first().and_then(Value::as_str).unwrap_or_default().to_string();
                let data_type = row.get(1).and_then(Value::as_str).unwrap_or("").to_string();
                let nullable = row
                    .get(2)
                    .and_then(Value::as_str)
                    .map(|value| value != "NO" && value != "N")
                    .unwrap_or(true);
                DbColumn {
                    name,
                    data_type,
                    nullable,
                }
            })
            .filter(|column| !column.name.is_empty())
            .collect())
    })
    .await
}

fn read_foreign_keys(state: &AppState, id: &str, table: &str) -> Result<Vec<DbForeignKey>, String> {
    let cache_key = format!("{id}\0{table}");
    if let Some(found) = state.db.foreign_keys.lock().unwrap().get(&cache_key).cloned() {
        return Ok(found);
    }
    let (conn, password) = session_conn(state, id)?;
    let sql = foreign_keys_sql(&conn.kind, table)?;
    let result = run_sql(state, id, &conn, password, &sql, 64)?;
    let keys = result
        .rows
        .iter()
        .filter_map(|row| {
            let column = row.first().and_then(Value::as_str)?.to_string();
            let ref_table = row.get(1).and_then(Value::as_str)?.to_string();
            let ref_column = row.get(2).and_then(Value::as_str)?.to_string();
            if column.is_empty() || ref_table.is_empty() || ref_column.is_empty() {
                None
            } else {
                Some(DbForeignKey {
                    column,
                    ref_table,
                    ref_column,
                })
            }
        })
        .collect::<Vec<_>>();
    state
        .db
        .foreign_keys
        .lock()
        .unwrap()
        .insert(cache_key, keys.clone());
    Ok(keys)
}

#[tauri::command]
pub async fn db_foreign_keys(
    app: tauri::AppHandle,
    id: String,
    table: String,
) -> Result<Vec<DbForeignKey>, String> {
    blocking(app, move |state| read_foreign_keys(state, &id, &table)).await
}

#[tauri::command]
pub async fn db_follow(
    app: tauri::AppHandle,
    id: String,
    table: String,
    column: String,
    value: String,
) -> Result<DbQueryResult, String> {
    blocking(app, move |state| {
        let keys = read_foreign_keys(state, &id, &table)?;
        let key = keys
            .iter()
            .find(|item| item.column.eq_ignore_ascii_case(&column))
            .cloned()
            .ok_or_else(|| "这一列没有外键".to_string())?;
        let (conn, password) = session_conn(state, &id)?;
        let sql = follow_sql(&conn.kind, &key.ref_table, &key.ref_column, &value)?;
        let statement = prepare_query(&sql, &conn.kind, 50, 0)?;
        let mut result = run_sql(state, &id, &conn, password, &statement, 50)?;
        result.ordered = true;
        Ok(result)
    })
    .await
}

#[tauri::command]
pub async fn db_query(
    app: tauri::AppHandle,
    id: String,
    sql: String,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<DbQueryResult, String> {
    blocking(app, move |state| {
        let (conn, password) = session_conn(state, &id)?;
        let limit = limit.unwrap_or(500).clamp(1, MAX_ROWS as u32) as usize;
        let offset = offset.unwrap_or(0) as usize;
        let statement = prepare_query(&sql, &conn.kind, limit, offset)?;
        let mut result = run_sql(state, &id, &conn, password, &statement, limit)?;
        result.ordered = has_top_level_order_by(&sql, &conn.kind);
        Ok(result)
    })
    .await
}

#[tauri::command]
pub async fn db_table_rows(
    app: tauri::AppHandle,
    id: String,
    table: String,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<DbQueryResult, String> {
    blocking(app, move |state| {
        let (conn, password) = session_conn(state, &id)?;
        let limit = limit.unwrap_or(500).clamp(1, MAX_ROWS as u32) as usize;
        let offset = offset.unwrap_or(0) as usize;
        // 多取一行，才能知道后面还有没有下一页。SQL 自己先截断的话，截断标志永远是假。
        let fetch = limit + 1;
        let mut show_failed = false;
        let order = if conn.kind == "mysql" {
            if let Some(columns) = cached_primary_key(state, &id, &table) {
                columns
            } else {
                match primary_key_sql(&table)
                    .and_then(|sql| run_sql(state, &id, &conn, password.clone(), &sql, 32))
                {
                    Ok(result) => {
                        let columns = index_columns(&result);
                        store_primary_key(state, &id, &table, columns.clone());
                        columns
                    }
                    // 连接断了不能记成“没有主键”，否则恢复后翻页仍会乱。
                    Err(_) => {
                        show_failed = true;
                        Vec::new()
                    }
                }
            }
        } else {
            Vec::new()
        };
        let sql = table_rows_sql(&conn.kind, &table, fetch, offset, &order)?;
        let ordered = if conn.kind == "mysql" {
            !order.is_empty()
        } else {
            true
        };
        match run_sql(state, &id, &conn, password.clone(), &sql, limit) {
            Err(error)
                if conn.kind != "mysql"
                    && (error.to_ascii_uppercase().contains("ROWID")
                        || error.contains("ORA-01445")
                        || error.contains("ORA-01446")) =>
            {
                let plain = sql.replace(" ORDER BY ROWID", "");
                run_sql(state, &id, &conn, password, &plain, limit).map(|mut result| {
                    result.ordered = false;
                    result
                })
            }
            Err(error) if conn.kind == "mysql" && !order.is_empty() && error.contains("1054") => {
                store_primary_key(state, &id, &table, Vec::new());
                let plain = table_rows_sql(&conn.kind, &table, fetch, offset, &[])?;
                run_sql(state, &id, &conn, password, &plain, limit).map(|mut result| {
                    result.ordered = false;
                    result
                })
            }
            Ok(mut result) => {
                result.ordered = ordered;
                if show_failed {
                    store_primary_key(state, &id, &table, Vec::new());
                }
                Ok(result)
            }
            Err(error) => Err(error),
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readonly_allows_queries() {
        for sql in [
            "select * from t",
            "  SELECT 1;",
            "-- comment\nSELECT 1",
            "/* x */ with a as (select 1) select * from a",
            "show tables",
            "show create table t",
            "explain select 1",
            "explain analyze select * from t",
            "pragma table_info(t)",
            "# comment\nSELECT 1",
            "(SELECT 1)",
            "( SELECT 1 )",
            "select ';' as a",
            "select 'a;b' from t",
            "select * from t where note = ' for update '",
            "with x as (select replace(a,'b','c') from t) select * from x",
            "with x as (select deleted_at, updated_at from t) select * from x",
            "select 1 /*! union select 2 */",
        ] {
            assert!(ensure_readonly(sql, "mysql").is_ok(), "should allow: {sql}");
        }
    }

    #[test]
    fn readonly_rejects_writes() {
        for sql in [
            "insert into t values (1)",
            "update t set a=1",
            "delete from t",
            "drop table t",
            "select 1; select 2",
            "select 1; drop table t",
            "create table x(a int)",
            "select * from t for update",
            "select * from t for share",
            "select * from t into outfile '/tmp/x'",
            "",
            // MySQL 8：WITH 可以直接跟写语句，EXPLAIN ANALYZE 会真正执行。
            "with x as (select 1) update t set a=1",
            "with x as (select 1) delete from t",
            "with x as (select 1) replace into t values (1)",
            "explain analyze delete from t",
            "explain analyze update t set a=1",
            "explain analyze with x as (select 1) insert into t select * from x",
            // MySQL 的 /*! 版本注释会被执行，里面的分号不能放过。
            "select 1 /*! ; drop table t */",
            // MySQL 中 --x 不是注释，整条语句不是查询。
            "--x; drop table t",
        ] {
            assert!(ensure_readonly(sql, "mysql").is_err(), "should reject: {sql}");
        }
    }

    #[test]
    fn readonly_oracle_dialect() {
        for sql in [
            "select 1 from dual",
            "select 'a\\' from dual",
            "select * from t where note = 'delete'",
            "with x as (select 1 from dual) select * from x",
        ] {
            assert!(ensure_readonly(sql, "oracle").is_ok(), "should allow: {sql}");
        }
        for sql in [
            // EXPLAIN PLAN 会写计划表；# 在 Oracle 里不是注释。
            "explain plan for delete from t",
            "explain plan for select 1 from dual",
            "# comment\nselect 1 from dual",
            "with x as (select 1 from dual) delete from t",
        ] {
            assert!(ensure_readonly(sql, "oracle").is_err(), "should reject: {sql}");
        }
    }

    #[test]
    fn quote_ident_escapes() {
        assert_eq!(quote_ident("mysql", "a`b").unwrap(), "`a``b`");
        assert_eq!(
            quote_ident("oracle", "a\"b").unwrap(),
            "\"a\"\"b\""
        );
        assert_eq!(
            quote_ident("oracle", "SCH.T").unwrap(),
            "\"SCH\".\"T\""
        );
        assert_eq!(quote_ident("mysql", "t").unwrap(), "`t`");
        assert!(quote_ident("mysql", "").is_err());
        assert!(quote_ident("mysql", "a..b").is_err());
        assert!(quote_ident("oracle", ".T").is_err());
    }

    #[test]
    fn columns_sql_escapes_and_validates() {
        let mysql = columns_sql("mysql", "EMP").unwrap();
        assert!(mysql.contains("table_name = 'EMP'"));
        assert!(columns_sql("oracle", "SCH.EMP").unwrap().contains("table_name = 'SCH.EMP'"));
        assert!(columns_sql("oracle", "EMP'; drop table x; --").is_err());
        assert!(columns_sql("oracle", "").is_err());
    }

    #[test]
    fn paging_checks_the_user_statement() {
        let write = "with x as (delete from t) select * from x";
        assert!(prepare_query(write, "mysql", 500, 0).is_err());
        assert!(prepare_query("select * from t for update", "oracle", 100, 0).is_err());
        let page = prepare_query("select * from t where id = 1", "oracle", 500, 500).unwrap();
        assert!(page.contains("OFFSET 500"));
        assert!(page.contains("FETCH NEXT 501"));
        assert!(ensure_readonly(&page, "oracle").is_ok());
        let ordered = prepare_query("select * from t order by id", "mysql", 500, 0).unwrap();
        assert!(ordered.contains("LIMIT 18446744073709551615"));
        assert!(ordered.contains("LIMIT 501 OFFSET 0"));
        let limited = prepare_query("select * from t order by id limit 10", "mysql", 500, 0).unwrap();
        assert!(!limited.contains("18446744073709551615"));
        let nested =
            prepare_query("select * from (select * from t limit 1) x order by id", "mysql", 500, 0)
                .unwrap();
        assert!(nested.contains("18446744073709551615"));
        let commented = prepare_query("select * from t order by id -- tail", "mysql", 500, 0).unwrap();
        assert!(commented.contains("\nLIMIT 18446744073709551615"));
    }

    #[test]
    fn order_by_in_text_or_subquery_does_not_count() {
        assert!(!has_top_level_order_by("select * from t where a = 'order by'", "mysql"));
        assert!(!has_top_level_order_by("select * from (select * from t order by a) x", "mysql"));
        assert!(has_top_level_order_by("select * from t order by a", "mysql"));
        assert!(has_top_level_limit("select * from t order by a limit 3", "mysql"));
        assert!(!has_top_level_limit("select * from (select * from t limit 1) x order by a", "mysql"));
    }

    #[test]
    fn follow_sql_quotes_text_and_keeps_numbers() {
        assert_eq!(
            follow_sql("mysql", "orders", "id", "15").unwrap(),
            "SELECT * FROM `orders` WHERE `id` = 15"
        );
        assert_eq!(
            follow_sql("mysql", "orders", "name", "O'Brien").unwrap(),
            "SELECT * FROM `orders` WHERE `name` = 'O''Brien'"
        );
        assert!(follow_sql("mysql", "orders", "name", "a\nb").is_err());
        assert!(foreign_keys_sql("mysql", "orders").unwrap().contains("table_name = 'orders'"));
        assert!(foreign_keys_sql("mysql", "bad'name").is_err());
    }

    #[test]
    fn table_rows_sql_per_kind() {
        assert_eq!(
            table_rows_sql("mysql", "t", 500, 0, &[]).unwrap(),
            "SELECT * FROM `t` LIMIT 500 OFFSET 0"
        );
        assert_eq!(
            table_rows_sql("mysql", "t", 500, 1000, &["id".into(), "name".into()]).unwrap(),
            "SELECT * FROM `t` ORDER BY `id`, `name` LIMIT 500 OFFSET 1000"
        );
        assert_eq!(
            table_rows_sql("oracle", "t", 500, 0, &[]).unwrap(),
            "SELECT * FROM \"t\" ORDER BY ROWID OFFSET 0 ROWS FETCH NEXT 500 ROWS ONLY"
        );
        assert_eq!(
            table_rows_sql("oracle", "t", 500, 1000, &[]).unwrap(),
            "SELECT * FROM \"t\" ORDER BY ROWID OFFSET 1000 ROWS FETCH NEXT 500 ROWS ONLY"
        );
        assert!(primary_key_sql("EMP").unwrap().contains("SHOW KEYS FROM `EMP`"));
        assert!(index_columns(&DbQueryResult {
            columns: vec!["Column_name".into(), "Seq_in_index".into()],
            rows: vec![
                vec![Value::String("b".into()), Value::Number(2.into())],
                vec![Value::String("a".into()), Value::Number(1.into())],
            ],
            elapsed_ms: 0,
            truncated: false,
            ordered: false,
        }) == vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn secrets_round_trip() {
        let dir = std::env::temp_dir().join(format!("glance-secrets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let data_dir = dir.clone();
        assert_eq!(get_password(&data_dir, "c1").unwrap(), None);
        set_password(&data_dir, "c1", Some("secret")).unwrap();
        assert_eq!(get_password(&data_dir, "c1").unwrap(), Some("secret".to_string()));
        // 空密码等同于清除
        set_password(&data_dir, "c1", Some("")).unwrap();
        assert_eq!(get_password(&data_dir, "c1").unwrap(), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            set_password(&data_dir, "c2", Some("x")).unwrap();
            let mode = fs::metadata(secrets_path(&data_dir))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_python_finds_installed_driver() {
        let dir = std::env::temp_dir().join("glance-db-test-data");
        let _ = std::fs::create_dir_all(&dir);
        let state = AppState::new(dir);
        let python = resolve_python(&state, "oracle");
        let capable = python_candidates()
            .into_iter()
            .filter(|candidate| candidate.is_file())
            .any(|candidate| python_has_driver(&candidate, "oracledb"));
        if capable {
            assert!(
                python_has_driver(&python, "oracledb"),
                "resolved interpreter {} does not have oracledb installed",
                python.display()
            );
        }
    }

    #[test]
    fn python_candidates_prefer_user_installs() {
        let list = python_candidates();
        let system = list
            .iter()
            .position(|path| path == Path::new("/usr/bin/python3"))
            .expect("system python is listed");
        for preferred in ["/opt/homebrew/bin/python3", "/usr/local/bin/python3"] {
            let index = list
                .iter()
                .position(|path| path == Path::new(preferred))
                .expect("candidate is listed");
            assert!(
                index < system,
                "{preferred} must be tried before the system python"
            );
        }
    }
}
