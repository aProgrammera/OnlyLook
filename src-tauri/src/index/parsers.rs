use crate::index::types::{ParsedFile, ParsedImport, ParsedSymbol};
use crate::lang::language_for_path;
use regex::Regex;
use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

const CONTROL_WORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "try", "return", "new", "throw", "else", "do",
    "case", "default", "break", "continue", "yield", "await", "super", "this", "typeof",
    "instanceof", "delete", "void", "using", "lock", "foreach", "fixed", "checked", "unchecked",
    "when", "match", "loop", "assert", "with", "function", "class", "interface", "enum", "record",
    "struct", "namespace", "import", "export", "package",
];

fn is_control(word: &str) -> bool {
    CONTROL_WORDS.contains(&word)
}

/// 访问修饰符等被回溯成"返回类型"时，这一行其实是构造器声明。
fn is_java_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "protected"
            | "private"
            | "static"
            | "final"
            | "abstract"
            | "synchronized"
            | "native"
            | "default"
            | "strictfp"
    )
}

/// 泛型参数里的逗号不算，顶层逗号说明这是多行调用参数列表的续行而不是返回类型。
fn has_top_level_comma(text: &str) -> bool {
    let mut depth = 0i32;
    for ch in text.chars() {
        match ch {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth <= 0 => return true,
            _ => {}
        }
    }
    false
}

fn is_type_kind(kind: &str) -> bool {
    matches!(
        kind,
        "class" | "interface" | "enum" | "record" | "annotation" | "struct" | "trait"
    )
}

fn clean_signature(line: &str) -> String {
    let trimmed = line.trim();
    let mut value = trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    while value.ends_with('{') || value.ends_with(';') {
        value.pop();
        value = value.trim_end().to_string();
    }
    value
}

/// 声明行只保留到 `{` 之前，单行方法体不进入签名。
fn declaration_signature(line: &str, body: Option<regex::Match<'_>>) -> String {
    match body {
        Some(body) if body.as_str().starts_with('{') && body.len() > 1 => line[..body.start()].trim().to_string(),
        _ => clean_signature(line),
    }
}

fn column_at(line: &str, byte_index: usize) -> u32 {
    line[..byte_index.min(line.len())].encode_utf16().count() as u32 + 1
}

fn is_comment_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.starts_with('#')
}

/// 去掉行尾的 // 注释（引号里的不算），好让 `void run() { // 说明` 这样的声明行能被匹配。
fn strip_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(open) => {
                if byte == b'\\' {
                    index += 1;
                } else if byte == open {
                    quote = None;
                }
            }
            None => {
                if byte == b'"' || byte == b'\'' {
                    quote = Some(byte);
                } else if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
                    return line[..index].trim_end();
                }
            }
        }
        index += 1;
    }
    line
}

/// 参数列表之后，声明可能还隔着 `throws X` 和单独一行的 `{`；返回声明的最后一行。
fn declaration_tail(lines: &[&str], from: usize) -> usize {
    let mut last = from;
    let mut in_throws = false;
    for _ in 0..4 {
        let Some(next) = next_code_line(lines, last) else {
            break;
        };
        let text = strip_line_comment(lines[next]).trim();
        let starts_throws = text.starts_with("throws ");
        if !(text.starts_with('{') || text.starts_with(';') || starts_throws || in_throws) {
            break;
        }
        last = next;
        if text.contains('{') || text.ends_with(';') {
            break;
        }
        in_throws = starts_throws || in_throws;
    }
    last
}

/// 圆括号的净增量，忽略双引号字符串里的括号。
fn paren_balance(text: &str) -> i32 {
    let mut balance = 0;
    let mut in_string = false;
    let mut escaped = false;
    for ch in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => balance += 1,
            ')' => balance -= 1,
            _ => {}
        }
    }
    balance
}

/// 参数列表跨行的方法声明（Spring 控制器里很常见）：把续行接到首行后面，让单行正则也能匹配。
/// 只处理以访问修饰符等开头、括号在首行没有闭合的行，字段初始化和普通调用不会被当成声明。
/// 返回拼好的文本和声明结束所在的行。
fn join_declaration(lines: &[&str], index: usize) -> Option<(String, usize)> {
    const MODIFIERS: [&str; 9] = [
        "public ", "protected ", "private ", "static ", "abstract ", "default ", "synchronized ",
        "final ", "native ",
    ];
    let first = strip_line_comment(lines[index]);
    let trimmed = first.trim_start();
    if !MODIFIERS.iter().any(|modifier| trimmed.starts_with(modifier)) {
        return None;
    }
    let paren = first.find('(')?;
    if first[..paren].contains('=') {
        return None;
    }
    let mut depth = paren_balance(first);
    if depth <= 0 {
        return None;
    }
    let mut joined = first.to_string();
    for (last, next) in lines.iter().enumerate().skip(index + 1).take(12) {
        let code = strip_line_comment(next);
        joined.push(' ');
        joined.push_str(code.trim());
        depth += paren_balance(code);
        if depth <= 0 {
            return Some((joined, last));
        }
    }
    None
}

fn line_is_code(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && !is_comment_line(line)
}

fn next_code_line(lines: &[&str], from: usize) -> Option<usize> {
    (from + 1..lines.len().min(from + 4)).find(|index| !lines[*index].trim().is_empty())
}

fn find_block_end(lines: &[&str], start: usize, start_byte: usize) -> usize {
    let mut depth = 0i32;
    let mut opened = false;
    let mut in_block_comment = false;
    let mut in_string: Option<char> = None;
    for (i, line) in lines.iter().enumerate().skip(start) {
        let line = *line;
        let begin = if i == start {
            start_byte.min(line.len())
        } else {
            0
        };
        let mut iter = line[begin..].char_indices().peekable();
        while let Some((offset, ch)) = iter.next() {
            let absolute = begin + offset;
            let next = line[absolute + ch.len_utf8()..].chars().next();
            if in_block_comment {
                if ch == '*' && next == Some('/') {
                    in_block_comment = false;
                    iter.next();
                }
                continue;
            }
            if let Some(quote) = in_string {
                if ch == '\\' {
                    iter.next();
                } else if ch == quote {
                    in_string = None;
                }
                continue;
            }
            if ch == '/' && next == Some('/') {
                break;
            }
            if ch == '/' && next == Some('*') {
                in_block_comment = true;
                iter.next();
                continue;
            }
            if ch == '"' || ch == '\'' || ch == '`' {
                in_string = Some(ch);
                continue;
            }
            if ch == '{' {
                depth += 1;
                opened = true;
            } else if ch == '}' {
                depth -= 1;
                if opened && depth <= 0 {
                    return i;
                }
            }
        }
        in_string = None;
    }
    if opened {
        lines.len().saturating_sub(1)
    } else {
        start
    }
}

fn extract_doc(lines: &[&str], decl_idx: usize, python: bool) -> Option<String> {
    let mut i = decl_idx as isize - 1;
    while i >= 0 {
        let trimmed = lines[i as usize].trim();
        if trimmed.is_empty() || trimmed.starts_with('@') {
            i -= 1;
            continue;
        }
        break;
    }
    if i < 0 {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let current = lines[i as usize].trim();
    if current.ends_with("*/") {
        let mut j = i;
        while j >= 0 {
            parts.insert(0, lines[j as usize].to_string());
            if lines[j as usize].contains("/**") || lines[j as usize].trim_start().starts_with("/*") {
                break;
            }
            j -= 1;
        }
        if j < 0 || !parts.first().map(|line| line.contains("/*")).unwrap_or(false) {
            return None;
        }
    } else {
        let prefix = if python { "#" } else { "//" };
        let mut j = i;
        while j >= 0 && lines[j as usize].trim_start().starts_with(prefix) {
            parts.insert(0, lines[j as usize].to_string());
            j -= 1;
        }
        if parts.is_empty() {
            return None;
        }
    }
    let cleaned = parts
        .iter()
        .map(|line| {
            let mut value = line.trim_start();
            for prefix in ["/**", "/*", "*/", "*", "//", "#"] {
                if value.starts_with(prefix) {
                    value = &value[prefix.len()..];
                    value = value.trim_start();
                }
            }
            value.trim_end().to_string()
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string();
    if cleaned.is_empty() {
        None
    } else if cleaned.chars().count() > 2000 {
        Some(cleaned.chars().take(2000).collect::<String>() + "…")
    } else {
        Some(cleaned)
    }
}

fn extract_python_docstring(lines: &[&str], decl_idx: usize, decl_indent: usize) -> Option<String> {
    for i in decl_idx + 1..lines.len().min(decl_idx + 8) {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = lines[i].chars().take_while(|ch| ch.is_whitespace()).count();
        if indent <= decl_indent {
            return None;
        }
        let quote = if trimmed.starts_with("\"\"\"") {
            "\"\"\""
        } else if trimmed.starts_with("'''") {
            "'''"
        } else {
            return None;
        };
        // 至少要容得下开头和结尾两组引号；`""""` 这种 4 个引号的行不能当成单行文档串。
        if trimmed.len() >= 6 && trimmed.ends_with(quote) {
            return Some(trimmed[3..trimmed.len() - 3].trim().to_string()).filter(|value| !value.is_empty());
        }
        let mut parts = vec![trimmed[3..].to_string()];
        for line in lines.iter().take(lines.len().min(i + 40)).skip(i + 1) {
            if let Some(end) = line.find(quote) {
                parts.push(line[..end].to_string());
                let value = parts.join("\n").trim().to_string();
                return if value.is_empty() { None } else { Some(value) };
            }
            parts.push((*line).to_string());
        }
        let value = parts.join("\n").trim().to_string();
        return if value.is_empty() { None } else { Some(value) };
    }
    None
}

fn add_symbol(
    symbols: &mut Vec<ParsedSymbol>,
    name: &str,
    kind: &str,
    line: u32,
    column: u32,
    end_line: u32,
    end_column: u32,
    signature: String,
    doc: Option<String>,
) {
    symbols.push(ParsedSymbol {
        name: name.to_string(),
        kind: kind.to_string(),
        line,
        column,
        end_line,
        end_column,
        container: None,
        signature,
        doc,
        depth: 0,
    });
}

fn assign_containers(symbols: &mut [ParsedSymbol]) {
    let type_indices: Vec<usize> = symbols
        .iter()
        .enumerate()
        .filter(|(_, symbol)| is_type_kind(&symbol.kind))
        .map(|(index, _)| index)
        .collect();
    let mut updates: Vec<(usize, Option<String>, u32)> = Vec::new();
    for (index, symbol) in symbols.iter().enumerate() {
        let mut containing: Vec<&ParsedSymbol> = type_indices
            .iter()
            .filter(|&&type_index| type_index != index)
            .map(|&type_index| &symbols[type_index])
            .filter(|candidate| {
                candidate.line <= symbol.line
                    && candidate.end_line >= symbol.end_line
                    && (candidate.end_line > candidate.line || symbol.end_line > symbol.line)
            })
            .collect();
        containing.sort_by(|a, b| {
            (b.end_line.saturating_sub(b.line)).cmp(&a.end_line.saturating_sub(a.line))
        });
        let container = if containing.is_empty() {
            None
        } else {
            Some(
                containing
                    .iter()
                    .map(|candidate| candidate.name.as_str())
                    .collect::<Vec<_>>()
                    .join("."),
            )
        };
        updates.push((index, container, containing.len() as u32));
    }
    for (index, container, depth) in updates {
        symbols[index].container = container;
        symbols[index].depth = depth;
    }
}

fn dedupe(mut symbols: Vec<ParsedSymbol>) -> Vec<ParsedSymbol> {
    let mut seen = HashSet::new();
    symbols.retain(|symbol| {
        seen.insert(format!(
            "{}|{}|{}|{}",
            symbol.name, symbol.line, symbol.column, symbol.kind
        ))
    });
    symbols
}

pub fn parse_file(path: &str, text: &str) -> ParsedFile {
    let language = language_for_path(path);
    let lines: Vec<&str> = text.lines().collect();
    let mut parsed = match language.as_str() {
        "java" | "groovy" => parse_java(path, &lines, &language),
        "kotlin" => parse_kotlin(path, &lines),
        "typescript" | "javascript" | "vue" | "svelte" => parse_typescript(path, &lines, &language),
        "python" => parse_python(path, &lines),
        "go" => parse_go(path, &lines),
        "rust" => parse_rust(path, &lines),
        "csharp" => parse_csharp(path, &lines),
        "c" | "cpp" => parse_cpp(path, &lines),
        "sql" => parse_sql(path, &lines),
        "xml" => parse_xml(path, text, &lines),
        "markdown" => parse_markdown(path, &lines),
        _ => ParsedFile {
            language,
            ..Default::default()
        },
    };
    parsed.symbols = dedupe(parsed.symbols);
    parsed.relations = type_relations(&parsed.symbols);
    if parsed.language == "rust" {
        parsed.relations.extend(rust_impl_relations(text));
    }
    parsed.calls = collect_calls(text);
    parsed
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn collect_calls(text: &str) -> Vec<(u32, String)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut line = 1u32;
    let mut index = 0usize;
    while index < bytes.len() && found.len() < 4000 {
        let byte = bytes[index];
        if byte == b'\n' {
            line += 1;
            index += 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'/') {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if byte == b'"' || byte == b'\'' || byte == b'`' {
            index += 1;
            while index < bytes.len() && bytes[index] != byte && bytes[index] != b'\n' {
                // 反斜杠后面如果就是换行，不能把换行一起吞掉，否则后面的行号都会少算。
                if bytes[index] == b'\\' && bytes.get(index + 1).is_some_and(|next| *next != b'\n') {
                    index += 1;
                }
                index += 1;
            }
            // 引号没闭合时停在换行上（`don't`、Rust 的 `'a` 生命周期），换行留给外层循环计数。
            if index < bytes.len() && bytes[index] == byte {
                index += 1;
            }
            continue;
        }
        if byte >= 128 {
            index += (byte.leading_ones() as usize).clamp(1, 4);
            continue;
        }
        if !is_word_byte(byte) {
            index += 1;
            continue;
        }
        let start = index;
        let start_line = line;
        index += 1;
        while index < bytes.len() && is_word_byte(bytes[index]) {
            index += 1;
        }
        let mut cursor = index;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'(') {
            continue;
        }
        let Ok(name) = std::str::from_utf8(&bytes[start..index]) else {
            continue;
        };
        if matches!(
            name,
            "if" | "for"
                | "while"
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
        ) {
            continue;
        }
        found.push((start_line, name.to_string()));
    }
    found
}

fn strip_generics(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for ch in text.chars() {
        match ch {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn type_word(text: &str) -> String {
    let text = text.split('(').next().unwrap_or(text).trim();
    let text = text.split_whitespace().next().unwrap_or(text);
    let text = text.rsplit('.').next().unwrap_or(text);
    text.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '$')
        .to_string()
}

fn split_parents(tail: &str) -> Vec<String> {
    let tail = tail
        .replace(" implements ", ",")
        .replace(" extends ", ",")
        .replace(" where ", ",");
    let mut names = Vec::new();
    for raw in tail.split(',') {
        let name = type_word(raw);
        if name.len() > 1
            && !is_control(&name)
            && !matches!(name.as_str(), "class" | "interface" | "extends" | "implements" | "where" | "object")
        {
            names.push(name);
        }
    }
    names
}

/// 从类型声明那一行取出父类和接口。泛型边界里的 extends 先剥掉。
fn parents_in_signature(signature: &str) -> Vec<String> {
    let plain = strip_generics(signature);
    let tail = if let Some(index) = plain.find(" extends ") {
        &plain[index + " extends ".len()..]
    } else if let Some(index) = plain.find(" implements ") {
        &plain[index + " implements ".len()..]
    } else if let Some(start) = plain.find('(') {
        let colon = plain.find(':').unwrap_or(usize::MAX);
        if start < colon {
            let end = plain.find(')').unwrap_or(plain.len());
            &plain[start + 1..end]
        } else {
            plain[plain.find(':').unwrap_or(0) + 1..].trim()
        }
    } else if let Some(index) = plain.find(':') {
        &plain[index + 1..]
    } else {
        return Vec::new();
    };
    let tail = tail.split('{').next().unwrap_or(tail);
    split_parents(tail)
}

fn type_relations(symbols: &[ParsedSymbol]) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for symbol in symbols {
        if !is_type_kind(&symbol.kind) {
            continue;
        }
        let parents = parents_in_signature(&symbol.signature);
        if !parents.is_empty() {
            out.push((symbol.name.clone(), parents));
        }
    }
    out
}

fn rust_impl_relations(text: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("impl") else {
            continue;
        };
        let Some((left, right)) = rest.split_once(" for ") else {
            continue;
        };
        let parent = type_word(left);
        let child = type_word(right.split('{').next().unwrap_or(right).split("where").next().unwrap_or(right));
        if parent.len() > 1 && child.len() > 1 && parent != child {
            out.push((child, vec![parent]));
        }
    }
    out
}

// ---------------------------------------------------------------- Java

static JAVA_TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(class|interface|enum|record|@interface)\s+([A-Za-z_$][\w$]*)").unwrap());
static JAVA_METHOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:(?:public|protected|private|static|final|abstract|synchronized|native|default|strictfp)\s+)*(?:<[^>]+>\s*)?([A-Za-z_$][\w$<>\[\].,? ]*?)\s+([A-Za-z_$][\w$]*)\s*\(([^;{}]*)\)\s*(?:throws\s+[^{;]+)?\s*(\{.*\}|[{;])?\s*$",
    )
    .unwrap()
});
static JAVA_CTOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:public|protected|private)\s+)?([A-Za-z_$][\w$]*)\s*\(([^;{}]*)\)\s*(?:throws\s+[^{;]+)?\s*(\{.*\}|[{;])?\s*$").unwrap()
});
static JAVA_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:public|protected|private|static|final|volatile|transient)\s+)+([A-Za-z_$][\w$<>\[\].,? ]*?)\s+([A-Za-z_$][\w$]*)\s*(?:=|;)").unwrap()
});
static JAVA_PACKAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*package\s+([\w.]+)\s*;").unwrap());
static JAVA_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*import\s+(static\s+)?([\w.*]+)\s*;").unwrap());
static ENUM_MEMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*([A-Z][A-Z0-9_]*)\s*(?:[,;(]|$)").unwrap());

fn parse_java(_path: &str, lines: &[&str], language: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    let mut package_name = None;
    for line in lines {
        if let Some(caps) = JAVA_PACKAGE.captures(line) {
            package_name = Some(caps[1].to_string());
        }
        if let Some(caps) = JAVA_IMPORT.captures(line) {
            let full = caps[2].to_string();
            let name = full.split('.').next_back().unwrap_or(&full).to_string();
            imports.push(ParsedImport {
                name,
                from: full,
                alias: None,
                is_static: caps.get(1).is_some(),
                is_namespace: false,
            });
        }
    }

    for (index, line) in lines.iter().enumerate() {
        if !line_is_code(line) {
            continue;
        }
        if let Some(caps) = JAVA_TYPE.captures(line) {
            let raw_kind = &caps[1];
            let kind = if raw_kind == "@interface" { "annotation" } else { raw_kind };
            let name = &caps[2];
            let name_byte = caps.get(2).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            add_symbol(
                &mut symbols,
                name,
                kind,
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        let trimmed = line.trim();
        // 这些语句行同样长成"类型 名字(参数)"的样子，不是方法声明。
        if ["return ", "new ", "throw ", "else "].iter().any(|prefix| trimmed.starts_with(prefix)) || trimmed.contains("->") {
            continue;
        }
        let code = strip_line_comment(line);
        let joined = if JAVA_METHOD.is_match(code) {
            None
        } else {
            join_declaration(lines, index)
        };
        let (head, head_last) = match &joined {
            Some((text, last)) => (text.as_str(), *last),
            None => (code, index),
        };
        if let Some(caps) = JAVA_METHOD.captures(head) {
            let return_type = caps[1].trim();
            let name = &caps[2];
            // void 是合法返回类型，不属于需要排除的控制关键字。
            if !is_control(name)
                && (return_type == "void" || !is_control(return_type))
                && !is_java_modifier(return_type)
                && !has_top_level_comma(return_type)
                && !return_type.contains('=')
                && !trimmed.starts_with('@')
            {
                let name_byte = caps.get(2).unwrap().start();
                let body = caps.get(4).map(|m| m.as_str()).unwrap_or("");
                let brace_line = if body.is_empty() {
                    declaration_tail(lines, head_last)
                } else {
                    head_last
                };
                let has_body = lines[brace_line].contains('{') || body.starts_with('{');
                let end_line = if has_body { find_block_end(lines, brace_line, 0) } else { head_last };
                add_symbol(
                    &mut symbols,
                    name,
                    "method",
                    index as u32 + 1,
                    column_at(line, name_byte),
                    end_line as u32 + 1,
                    lines[end_line].encode_utf16().count() as u32 + 1,
                    declaration_signature(head, caps.get(4)),
                    extract_doc(lines, index, false),
                );
                continue;
            }
        }
        if let Some(caps) = JAVA_CTOR.captures(code) {
            let name = &caps[1];
            if symbols.iter().any(|symbol| is_type_kind(&symbol.kind) && symbol.name == name) && !is_control(name) {
                let name_byte = caps.get(1).unwrap().start();
                let has_body = caps
                    .get(3)
                    .map(|m| m.as_str().starts_with('{'))
                    .unwrap_or(false);
                let end_line = if has_body { find_block_end(lines, index, name_byte) } else { index };
                add_symbol(
                    &mut symbols,
                    name,
                    "constructor",
                    index as u32 + 1,
                    column_at(line, name_byte),
                    end_line as u32 + 1,
                    lines[end_line].encode_utf16().count() as u32 + 1,
                    declaration_signature(line, caps.get(3)),
                    extract_doc(lines, index, false),
                );
                continue;
            }
        }
        if !line.contains('(') {
            if let Some(caps) = JAVA_FIELD.captures(line) {
                let field_type = caps[1].trim();
                let name = &caps[2];
                if !is_control(name) && !is_control(field_type) && field_type.len() < 120 {
                    let name_byte = caps.get(2).unwrap().start();
                    let kind = if line.contains("static") && line.contains("final") {
                        "constant"
                    } else {
                        "field"
                    };
                    add_symbol(
                        &mut symbols,
                        name,
                        kind,
                        index as u32 + 1,
                        column_at(line, name_byte),
                        index as u32 + 1,
                        line.encode_utf16().count() as u32 + 1,
                        clean_signature(line),
                        extract_doc(lines, index, false),
                    );
                }
            }
        }
    }

    let enum_indices: Vec<usize> = symbols
        .iter()
        .enumerate()
        .filter(|(_, symbol)| symbol.kind == "enum")
        .map(|(index, _)| index)
        .collect();
    for enum_index in enum_indices {
        let enum_symbol = symbols[enum_index].clone();
        for line_index in (enum_symbol.line as usize - 1)..(enum_symbol.end_line as usize).min(lines.len()) {
            if let Some(caps) = ENUM_MEMBER.captures(lines[line_index]) {
                let name = &caps[1];
                let name_byte = caps.get(1).unwrap().start();
                add_symbol(
                    &mut symbols,
                    name,
                    "enumMember",
                    line_index as u32 + 1,
                    column_at(lines[line_index], name_byte),
                    line_index as u32 + 1,
                    lines[line_index].encode_utf16().count() as u32 + 1,
                    lines[line_index].trim().to_string(),
                    extract_doc(lines, line_index, false),
                );
            }
        }
    }

    assign_containers(&mut symbols);
    ParsedFile {
        language: language.to_string(),
        package_name,
        imports,
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

// ---------------------------------------------------------------- Kotlin

static KOTLIN_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:public|private|protected|internal|open|abstract|sealed|data|enum|annotation|inner|value|fun)\s+)*(class|interface|object)\s+([A-Za-z_$][\w$]*)").unwrap()
});
static KOTLIN_FUN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:public|private|protected|internal|open|override|suspend|inline|operator|infix|tailrec|external|actual|expect|abstract)\s+)*fun\s+(?:<[^>]+>\s*)?([A-Za-z_$][\w$]*)\s*\(").unwrap()
});
static KOTLIN_PACKAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*package\s+([\w.]+)").unwrap());
static KOTLIN_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*import\s+([\w.*]+)(?:\s+as\s+(\w+))?").unwrap());

fn parse_kotlin(_path: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    let mut package_name = None;
    for line in lines {
        if let Some(caps) = KOTLIN_PACKAGE.captures(line) {
            package_name = Some(caps[1].to_string());
        }
        if let Some(caps) = KOTLIN_IMPORT.captures(line) {
            let full = caps[1].to_string();
            let star = full.ends_with(".*");
            let original = full
                .trim_end_matches(".*")
                .rsplit('.')
                .next()
                .unwrap_or(&full)
                .to_string();
            imports.push(ParsedImport {
                name: if star { "*".into() } else { original },
                from: full,
                alias: caps.get(2).map(|item| item.as_str().to_string()),
                is_static: false,
                is_namespace: star,
            });
        }
    }
    for (index, line) in lines.iter().enumerate() {
        if !line_is_code(line) {
            continue;
        }
        if let Some(caps) = KOTLIN_TYPE.captures(line) {
            let name = &caps[2];
            let name_byte = caps.get(2).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            let kind = if &caps[1] == "interface" { "interface" } else { "class" };
            add_symbol(
                &mut symbols,
                name,
                kind,
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = KOTLIN_FUN.captures(line) {
            let name = &caps[1];
            let name_byte = caps.get(1).unwrap().start();
            let end_line = if line.contains('{') { find_block_end(lines, index, name_byte) } else { index };
            add_symbol(
                &mut symbols,
                name,
                "function",
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
        }
    }
    assign_containers(&mut symbols);
    ParsedFile {
        language: "kotlin".into(),
        package_name,
        imports,
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

// ---------------------------------------------------------------- TypeScript / Vue

static TS_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*import\s+(?:type\s+)?(?:([A-Za-z_$][\w$]*)\s*,?\s*)?(?:\{([^}]*)\}|\*\s+as\s+([A-Za-z_$][\w$]*)|([A-Za-z_$][\w$]*))?\s*from\s*['"]([^'"]+)['"]"#).unwrap()
});
static TS_REEXPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*export\s*\{([^}]*)\}\s*from\s*['"]([^'"]+)['"]"#).unwrap()
});
static TS_TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(class|interface|enum)\s+([A-Za-z_$][\w$]*)").unwrap());
static TS_TYPE_ALIAS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+)?(?:declare\s+)?type\s+([A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*=").unwrap()
});
static TS_FUNCTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:async\s+)?function\s+([A-Za-z_$][\w$]*)\s*\(").unwrap()
});
static TS_ARROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*(?::[^=]+)?=\s*(?:async\s*)?(?:\([^)]*\)|[A-Za-z_$][\w$]*)\s*=>").unwrap()
});
static TS_VAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*(?::[^=]+)?=").unwrap()
});
static TS_METHOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:public|private|protected|static|async|get|set|readonly|override|abstract|declare)\s+)*([A-Za-z_$][\w$]*)\s*(?:<[^>]*>)?\s*\(([^)]*)\)\s*(?::\s*[^={]+)?\s*\{").unwrap()
});
static IMPORT_ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z_$][\w$]*)\s+as\s+([A-Za-z_$][\w$]*)$").unwrap());
static SIMPLE_IDENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_$][\w$]*$").unwrap());

fn push_named_imports(imports: &mut Vec<ParsedImport>, from: &str, names: &str) {
    for part in names.split(',') {
        let bit = part.trim();
        if bit.is_empty() {
            continue;
        }
        if let Some(caps) = IMPORT_ALIAS.captures(bit) {
            imports.push(ParsedImport {
                name: caps[1].to_string(),
                from: from.to_string(),
                alias: Some(caps[2].to_string()),
                is_static: false,
                is_namespace: false,
            });
        } else if SIMPLE_IDENT.is_match(bit) {
            imports.push(ParsedImport {
                name: bit.to_string(),
                from: from.to_string(),
                alias: None,
                is_static: false,
                is_namespace: false,
            });
        }
    }
}

fn parse_typescript(path: &str, lines: &[&str], language: &str) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    let mut index = 0usize;
    while let Some(line) = lines.get(index) {
        let trimmed = line.trim_start();
        // 具名导入经常跨行书写，`from '…'` 落在后面某一行，拼成一行再解析。
        let starts_block = trimmed.starts_with("import") || trimmed.starts_with("export");
        let joined;
        let statement: &str = if starts_block
            && line.contains('{')
            && !line.contains(['\'', '"'])
            && !TS_IMPORT.is_match(line)
            && !TS_REEXPORT.is_match(line)
        {
            let mut end = index;
            let mut parts: Vec<&str> = vec![trimmed.trim_end()];
            while end + 1 < lines.len() && end - index < 60 {
                let next = lines[end + 1].trim();
                // 对象字面量也会走到这里，遇到下一条语句就停，不能把它一起吞掉。
                if next.starts_with("import") || next.starts_with("export") || next.starts_with('<') {
                    break;
                }
                end += 1;
                parts.push(next);
                if next.contains(['\'', '"']) || next.contains(';') {
                    break;
                }
            }
            joined = parts.join(" ");
            index = end + 1;
            &joined
        } else {
            index += 1;
            line
        };
        if let Some(caps) = TS_IMPORT.captures(statement) {
            let from = caps[5].to_string();
            if let Some(default_name) = caps.get(1) {
                imports.push(ParsedImport {
                    name: default_name.as_str().to_string(),
                    from: from.clone(),
                    alias: None,
                    is_static: false,
                    is_namespace: false,
                });
            }
            if let Some(named) = caps.get(2) {
                push_named_imports(&mut imports, &from, named.as_str());
            }
            if let Some(namespace) = caps.get(3) {
                imports.push(ParsedImport {
                    name: namespace.as_str().to_string(),
                    from: from.clone(),
                    alias: None,
                    is_static: false,
                    is_namespace: true,
                });
            }
            if let Some(default_name) = caps.get(4) {
                imports.push(ParsedImport {
                    name: default_name.as_str().to_string(),
                    from,
                    alias: None,
                    is_static: false,
                    is_namespace: false,
                });
            }
        }
        if let Some(caps) = TS_REEXPORT.captures(statement) {
            push_named_imports(&mut imports, &caps[2], &caps[1]);
        }
    }

    for (index, line) in lines.iter().enumerate() {
        if !line_is_code(line) {
            continue;
        }
        if let Some(caps) = TS_TYPE.captures(line) {
            let name = &caps[2];
            let name_byte = caps.get(2).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            add_symbol(
                &mut symbols,
                name,
                &caps[1],
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = TS_TYPE_ALIAS.captures(line) {
            let name = &caps[1];
            let name_byte = caps.get(1).unwrap().start();
            add_symbol(
                &mut symbols,
                name,
                "type",
                index as u32 + 1,
                column_at(line, name_byte),
                index as u32 + 1,
                line.encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = TS_FUNCTION.captures(line) {
            let name = &caps[1];
            let name_byte = caps.get(1).unwrap().start();
            let end_line = if line.contains('{') { find_block_end(lines, index, name_byte) } else { index };
            add_symbol(
                &mut symbols,
                name,
                "function",
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = TS_ARROW.captures(line) {
            let name = &caps[1];
            let name_byte = caps.get(1).unwrap().start();
            let end_line = if line.contains('{') { find_block_end(lines, index, name_byte) } else { index };
            add_symbol(
                &mut symbols,
                name,
                "function",
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = TS_VAR.captures(line) {
            let name = &caps[1];
            if line.trim_start().starts_with("return") {
                continue;
            }
            let name_byte = caps.get(1).unwrap().start();
            let kind = if line.trim_start().starts_with("const") || line.trim_start().starts_with("export const") {
                "constant"
            } else {
                "variable"
            };
            add_symbol(
                &mut symbols,
                name,
                kind,
                index as u32 + 1,
                column_at(line, name_byte),
                index as u32 + 1,
                line.encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
        }
    }

    let type_ranges: Vec<(u32, u32)> = symbols
        .iter()
        .filter(|symbol| is_type_kind(&symbol.kind))
        .map(|symbol| (symbol.line, symbol.end_line))
        .collect();
    for (index, line) in lines.iter().enumerate() {
        if !line_is_code(line) {
            continue;
        }
        let line_number = index as u32 + 1;
        if !type_ranges
            .iter()
            .any(|(start, end)| *start <= line_number && *end >= line_number)
        {
            continue;
        }
        if let Some(caps) = TS_METHOD.captures(line) {
            let name = &caps[1];
            if is_control(name) {
                continue;
            }
            let name_byte = caps.get(1).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            add_symbol(
                &mut symbols,
                name,
                if name == "constructor" { "constructor" } else { "method" },
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
        }
    }

    if language == "vue" || language == "svelte" {
        let name = pascal_case(
            Path::new(path)
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or(path),
        );
        symbols.insert(
            0,
            ParsedSymbol {
                name: name.clone(),
                kind: "component".into(),
                line: 1,
                column: 1,
                end_line: lines.len() as u32,
                end_column: lines.last().map(|line| line.encode_utf16().count() as u32 + 1).unwrap_or(1),
                container: None,
                signature: format!("<{name}>"),
                doc: None,
                depth: 0,
            },
        );
    }

    assign_containers(&mut symbols);
    ParsedFile {
        language: language.to_string(),
        package_name: None,
        imports,
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

fn pascal_case(input: &str) -> String {
    input
        .split(|ch: char| ch == '-' || ch == '_' || ch == '.' || ch.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------- Python

static PY_FROM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*from\s+([\w.]+)\s+import\s+(.+)$").unwrap());
static PY_IMPORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*import\s+(.+)$").unwrap());
static PY_CLASS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)class\s+([A-Za-z_]\w*)").unwrap());
static PY_DEF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)(?:async\s+)?def\s+([A-Za-z_]\w*)").unwrap());
static PY_CONST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Z][A-Z0-9_]*)\s*=").unwrap());
static PY_ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z_]\w*)\s+as\s+([A-Za-z_]\w*)$").unwrap());
static PY_DOTTED_ALIAS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([\w.]+)\s+as\s+([A-Za-z_]\w*)$").unwrap());

fn parse_python(_path: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    for line in lines {
        if let Some(caps) = PY_FROM.captures(line) {
            let from = caps[1].to_string();
            for part in caps[2].split(',') {
                let bit = part.trim().replace(['(', ')'], "");
                if bit.is_empty() {
                    continue;
                }
                if let Some(alias_caps) = PY_ALIAS.captures(&bit) {
                    imports.push(ParsedImport {
                        name: alias_caps[1].to_string(),
                        from: from.clone(),
                        alias: Some(alias_caps[2].to_string()),
                        is_static: false,
                        is_namespace: false,
                    });
                } else {
                    imports.push(ParsedImport {
                        name: bit,
                        from: from.clone(),
                        alias: None,
                        is_static: false,
                        is_namespace: false,
                    });
                }
            }
        } else if let Some(caps) = PY_IMPORT.captures(line) {
            for part in caps[1].split(',') {
                let bit = part.trim();
                if bit.is_empty() {
                    continue;
                }
                let (name, from, alias) = if let Some(alias_caps) = PY_DOTTED_ALIAS.captures(bit) {
                    (
                        alias_caps[1].split('.').next().unwrap_or(&alias_caps[1]).to_string(),
                        alias_caps[1].to_string(),
                        Some(alias_caps[2].to_string()),
                    )
                } else {
                    (
                        bit.split('.').next().unwrap_or(bit).to_string(),
                        bit.to_string(),
                        None,
                    )
                };
                imports.push(ParsedImport {
                    name,
                    from,
                    alias,
                    is_static: false,
                    is_namespace: false,
                });
            }
        }
    }

    let mut stack: Vec<(usize, String, u32)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if !line_is_code(line) {
            continue;
        }
        let indent = line.chars().take_while(|ch| ch.is_whitespace()).count();
        while let Some((top_indent, _, _)) = stack.last() {
            if indent <= *top_indent {
                stack.pop();
            } else {
                break;
            }
        }
        if let Some(caps) = PY_CLASS.captures(line) {
            let name = caps[2].to_string();
            let name_byte = caps.get(2).unwrap().start();
            let end_line = python_block_end(lines, index, indent);
            let container = if stack.is_empty() {
                None
            } else {
                Some(stack.iter().map(|(_, name, _)| name.as_str()).collect::<Vec<_>>().join("."))
            };
            let depth = stack.len() as u32;
            add_symbol(
                &mut symbols,
                &name,
                "class",
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_python_docstring(lines, index, indent).or_else(|| extract_doc(lines, index, true)),
            );
            if let Some(symbol) = symbols.last_mut() {
                symbol.container = container;
                symbol.depth = depth;
            }
            stack.push((indent, name, end_line as u32 + 1));
            continue;
        }
        if let Some(caps) = PY_DEF.captures(line) {
            let name = caps[2].to_string();
            let name_byte = caps.get(2).unwrap().start();
            let end_line = python_block_end(lines, index, indent);
            let container = if stack.is_empty() {
                None
            } else {
                Some(stack.iter().map(|(_, name, _)| name.as_str()).collect::<Vec<_>>().join("."))
            };
            let depth = stack.len() as u32;
            add_symbol(
                &mut symbols,
                &name,
                "function",
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_python_docstring(lines, index, indent).or_else(|| extract_doc(lines, index, true)),
            );
            if let Some(symbol) = symbols.last_mut() {
                symbol.container = container;
                symbol.depth = depth;
            }
            stack.push((indent, name, end_line as u32 + 1));
            continue;
        }
        if let Some(caps) = PY_CONST.captures(line) {
            let name = &caps[1];
            let name_byte = caps.get(1).unwrap().start();
            add_symbol(
                &mut symbols,
                name,
                "constant",
                index as u32 + 1,
                column_at(line, name_byte),
                index as u32 + 1,
                line.encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, true),
            );
        }
    }
    ParsedFile {
        language: "python".into(),
        package_name: None,
        imports,
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

fn python_block_end(lines: &[&str], start: usize, indent: usize) -> usize {
    let mut last = start;
    for (index, line) in lines.iter().enumerate().skip(start + 1) {
        if line.trim().is_empty() {
            continue;
        }
        let line_indent = line.chars().take_while(|ch| ch.is_whitespace()).count();
        if line_indent <= indent {
            break;
        }
        last = index;
    }
    last
}

// ---------------------------------------------------------------- Go

static GO_FUNC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^func\s+(?:\(([^)]*)\)\s*)?([A-Za-z_]\w*)\s*\(").unwrap());
static GO_TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^type\s+([A-Za-z_]\w*)\s+(struct|interface|func|map|\[|chan|\*|\w+)").unwrap());
static GO_DECL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:const|var)\s+([A-Za-z_]\w*)").unwrap());
static GO_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*import\s+(?:\(\s*)?(?:(\.|_|\w+)\s+)?"([^"]+)""#).unwrap()
});

fn parse_go(_path: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(caps) = GO_IMPORT.captures(line) {
            let full = caps[2].to_string();
            let alias = caps.get(1).map(|item| item.as_str().to_string());
            if alias.as_deref() == Some("_") {
                continue;
            }
            let namespace = alias.as_deref() == Some(".");
            imports.push(ParsedImport {
                name: full.rsplit('/').next().unwrap_or(&full).to_string(),
                from: full,
                alias: if namespace { None } else { alias },
                is_static: false,
                is_namespace: namespace,
            });
        }
        if let Some(caps) = GO_FUNC.captures(line) {
            let name = &caps[2];
            let name_byte = caps.get(2).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            let receiver = caps
                .get(1)
                .and_then(|m| m.as_str().split_whitespace().last())
                .map(|value| value.trim_start_matches('*').to_string());
            add_symbol(
                &mut symbols,
                name,
                if receiver.is_some() { "method" } else { "function" },
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            if let Some(symbol) = symbols.last_mut() {
                symbol.container = receiver;
                symbol.depth = if symbol.container.is_some() { 1 } else { 0 };
            }
            continue;
        }
        if let Some(caps) = GO_TYPE.captures(line) {
            let name = &caps[1];
            let name_byte = caps.get(1).unwrap().start();
            let end_line = if line.contains('{') { find_block_end(lines, index, name_byte) } else { index };
            add_symbol(
                &mut symbols,
                name,
                if &caps[2] == "interface" { "interface" } else { "type" },
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = GO_DECL.captures(line) {
            let name = &caps[1];
            add_symbol(
                &mut symbols,
                name,
                "variable",
                index as u32 + 1,
                column_at(line, caps.get(1).unwrap().start()),
                index as u32 + 1,
                line.encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
        }
    }
    ParsedFile {
        language: "go".into(),
        package_name: None,
        imports,
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

// ---------------------------------------------------------------- Rust

static RUST_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_]\w*)").unwrap()
});
static RUST_TYPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(struct|enum|trait|type|mod)\s+([A-Za-z_]\w*)").unwrap()
});
static RUST_CONST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(const|static)\s+([A-Za-z_]\w*)").unwrap()
});
static RUST_USE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*use\s+([^;]+);").unwrap());

fn push_rust_binding(imports: &mut Vec<ParsedImport>, path: &str, name: &str, alias: Option<String>) {
    let name = name.trim();
    if name.is_empty() || matches!(name, "self" | "super" | "crate") {
        return;
    }
    imports.push(ParsedImport {
        name: name.to_string(),
        from: path.trim().to_string(),
        alias,
        is_static: false,
        is_namespace: name == "*",
    });
}

fn push_rust_use(imports: &mut Vec<ParsedImport>, raw: &str) {
    let full = raw.trim().trim_end_matches(';').trim();
    if let Some((prefix, body)) = full.split_once('{') {
        let prefix = prefix.trim().trim_end_matches("::");
        let body = body.trim().trim_end_matches('}').trim();
        for part in body.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some((name, alias)) = part.split_once(" as ") {
                let name = name.trim();
                let path = if prefix.is_empty() {
                    name.to_string()
                } else {
                    format!("{prefix}::{name}")
                };
                push_rust_binding(imports, &path, name, Some(alias.trim().to_string()));
            } else {
                let path = if prefix.is_empty() {
                    part.to_string()
                } else {
                    format!("{prefix}::{part}")
                };
                let name = part.rsplit("::").next().unwrap_or(part);
                push_rust_binding(imports, &path, name, None);
            }
        }
        return;
    }
    if let Some((path, alias)) = full.rsplit_once(" as ") {
        let name = path.rsplit("::").next().unwrap_or(path).trim();
        push_rust_binding(imports, path.trim(), name, Some(alias.trim().to_string()));
        return;
    }
    let name = full.rsplit("::").next().unwrap_or(full).trim();
    push_rust_binding(imports, full, name, None);
}

fn parse_rust(_path: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(caps) = RUST_USE.captures(line) {
            push_rust_use(&mut imports, caps[1].trim());
        }
        if let Some(caps) = RUST_FN.captures(line) {
            let name = &caps[1];
            let name_byte = caps.get(1).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            add_symbol(
                &mut symbols,
                name,
                "function",
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = RUST_TYPE.captures(line) {
            let name = &caps[2];
            let name_byte = caps.get(2).unwrap().start();
            let end_line = if line.contains('{') { find_block_end(lines, index, name_byte) } else { index };
            let kind = match &caps[1] {
                "trait" => "interface",
                "enum" => "enum",
                "mod" => "module",
                _ => "class",
            };
            add_symbol(
                &mut symbols,
                name,
                kind,
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = RUST_CONST.captures(line) {
            let name = &caps[2];
            add_symbol(
                &mut symbols,
                name,
                "constant",
                index as u32 + 1,
                column_at(line, caps.get(2).unwrap().start()),
                index as u32 + 1,
                line.encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
        }
    }
    ParsedFile {
        language: "rust".into(),
        package_name: None,
        imports,
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

// ---------------------------------------------------------------- C# / C++

static CS_TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(class|interface|enum|record|struct)\s+([A-Za-z_]\w*)").unwrap());
static CS_METHOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:(?:public|private|protected|internal|static|virtual|override|abstract|async|sealed|new|partial|extern|unsafe)\s+)+([A-Za-z_][\w<>\[\].,? ]*?)\s+([A-Za-z_]\w*)\s*\(([^)]*)\)").unwrap()
});
static CS_USING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*using\s+([\w.]+)\s*;").unwrap());

fn parse_csharp(_path: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(caps) = CS_USING.captures(line) {
            let full = caps[1].to_string();
            imports.push(ParsedImport {
                name: full.split('.').next_back().unwrap_or(&full).to_string(),
                from: full,
                alias: None,
                is_static: false,
                is_namespace: false,
            });
        }
        if let Some(caps) = CS_TYPE.captures(line) {
            let name = &caps[2];
            let name_byte = caps.get(2).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            let kind = if &caps[1] == "struct" { "class" } else { &caps[1] };
            add_symbol(
                &mut symbols,
                name,
                kind,
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = CS_METHOD.captures(line) {
            let name = &caps[2];
            if is_control(name) {
                continue;
            }
            let name_byte = caps.get(2).unwrap().start();
            let end_line = if line.contains('{') { find_block_end(lines, index, name_byte) } else { index };
            add_symbol(
                &mut symbols,
                name,
                "method",
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
        }
    }
    assign_containers(&mut symbols);
    ParsedFile {
        language: "csharp".into(),
        package_name: None,
        imports,
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

static CPP_TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(class|struct|enum|namespace)\s+([A-Za-z_]\w*)").unwrap());
static CPP_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:[\w:<>,*&\[\]\s]+\s+)?([A-Za-z_]\w*)\s*\([^;]*\)\s*(?:const\s*)?\{").unwrap()
});
static CPP_INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*#include\s*[<"]([^>"]+)[>"]"#).unwrap());

fn parse_cpp(_path: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(caps) = CPP_INCLUDE.captures(line) {
            let full = caps[1].to_string();
            imports.push(ParsedImport {
                name: full.split('/').next_back().unwrap_or(&full).to_string(),
                from: full,
                alias: None,
                is_static: false,
                is_namespace: false,
            });
        }
        if let Some(caps) = CPP_TYPE.captures(line) {
            let name = &caps[2];
            let name_byte = caps.get(2).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            let kind = match &caps[1] {
                "namespace" => "module",
                "enum" => "enum",
                _ => "class",
            };
            add_symbol(
                &mut symbols,
                name,
                kind,
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
            continue;
        }
        if let Some(caps) = CPP_FN.captures(line) {
            let name = &caps[1];
            if is_control(name) {
                continue;
            }
            let name_byte = caps.get(1).unwrap().start();
            let end_line = find_block_end(lines, index, name_byte);
            add_symbol(
                &mut symbols,
                name,
                "function",
                index as u32 + 1,
                column_at(line, name_byte),
                end_line as u32 + 1,
                lines[end_line].encode_utf16().count() as u32 + 1,
                clean_signature(line),
                extract_doc(lines, index, false),
            );
        }
    }
    assign_containers(&mut symbols);
    ParsedFile {
        language: "cpp".into(),
        package_name: None,
        imports,
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

// ---------------------------------------------------------------- SQL

static SQL_CREATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^\s*CREATE\s+(?:OR\s+REPLACE\s+)?(?:EDITIONABLE\s+)?(TABLE|VIEW|MATERIALIZED\s+VIEW|PROCEDURE|FUNCTION|PACKAGE\s+BODY|PACKAGE|TRIGGER|INDEX|SEQUENCE|TYPE\s+BODY|TYPE)\s+(?:IF\s+NOT\s+EXISTS\s+)?([\w."$#]+)"#).unwrap()
});

fn parse_sql(_path: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(caps) = SQL_CREATE.captures(line) else {
            continue;
        };
        let raw_kind = caps[1].to_uppercase();
        let kind = if raw_kind == "TABLE" {
            "table"
        } else if raw_kind.contains("VIEW") {
            "view"
        } else if raw_kind.contains("PROCEDURE")
            || raw_kind.contains("FUNCTION")
            || raw_kind.contains("PACKAGE")
        {
            "procedure"
        } else {
            "other"
        };
        let raw_name = caps[2].replace('"', "");
        let name = raw_name.split('.').next_back().unwrap_or(&raw_name).to_string();
        add_symbol(
            &mut symbols,
            &name,
            kind,
            index as u32 + 1,
            column_at(line, caps.get(2).unwrap().start()),
            index as u32 + 1,
            line.encode_utf16().count() as u32 + 1,
            clean_signature(line),
            extract_doc(lines, index, false),
        );
    }
    ParsedFile {
        language: "sql".into(),
        package_name: None,
        imports: Vec::new(),
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

// ---------------------------------------------------------------- XML (MyBatis)

static XML_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)<(select|insert|update|delete|resultMap|sql|parameterMap)\b([^>]*)>").unwrap()
});
static XML_NAMESPACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<mapper\b[^>]*namespace\s*=\s*["']([^"']+)["']"#).unwrap());
static XML_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\bid\s*=\s*["']([^"']+)["']"#).unwrap());

fn parse_xml(_path: &str, text: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    let namespace = XML_NAMESPACE.captures(text).map(|caps| caps[1].to_string());
    let container = namespace
        .as_ref()
        .and_then(|value| value.split('.').next_back())
        .map(|value| value.to_string());
    for caps in XML_TAG.captures_iter(text) {
        let tag = &caps[1];
        let Some(id_caps) = XML_ID.captures(&caps[2]) else {
            continue;
        };
        let id = id_caps[1].to_string();
        let start = caps.get(0).unwrap().start();
        let line = text[..start].matches('\n').count() as u32 + 1;
        let line_start = text[..start].rfind('\n').map(|index| index + 1).unwrap_or(0);
        let column = text[line_start..start].encode_utf16().count() as u32 + 1;
        let end_column = lines
            .get(line as usize - 1)
            .map(|value| value.encode_utf16().count() as u32 + 1)
            .unwrap_or(column + 1);
        add_symbol(
            &mut symbols,
            &id,
            "statement",
            line,
            column,
            line,
            end_column,
            format!("{tag} {id}"),
            namespace.as_ref().map(|value| format!("namespace {value}")),
        );
        if let Some(symbol) = symbols.last_mut() {
            symbol.container = container.clone();
            symbol.depth = if container.is_some() { 1 } else { 0 };
        }
    }
    ParsedFile {
        language: "xml".into(),
        package_name: None,
        imports: Vec::new(),
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

// ---------------------------------------------------------------- Markdown

static MD_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})\s+(.+?)\s*#*\s*$").unwrap());

fn parse_markdown(_path: &str, lines: &[&str]) -> ParsedFile {
    let mut symbols = Vec::new();
    let mut in_fence = false;
    for (index, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(caps) = MD_HEADING.captures(line) {
            let name = caps[2].to_string();
            add_symbol(
                &mut symbols,
                &name,
                "heading",
                index as u32 + 1,
                column_at(line, caps.get(2).unwrap().start()),
                index as u32 + 1,
                line.encode_utf16().count() as u32 + 1,
                line.trim().to_string(),
                None,
            );
            if let Some(symbol) = symbols.last_mut() {
                symbol.depth = caps[1].len() as u32 - 1;
            }
        }
    }
    ParsedFile {
        language: "markdown".into(),
        package_name: None,
        imports: Vec::new(),
        symbols,
        relations: Vec::new(),
        calls: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_parents_ignore_generic_bounds() {
        let parents = parents_in_signature("public class Job<T extends Box> extends Base implements Runnable {");
        assert_eq!(parents, vec!["Base".to_string(), "Runnable".to_string()]);
        let kotlin = parents_in_signature("class Main : Person()");
        assert_eq!(kotlin, vec!["Person".to_string()]);
        let python = parents_in_signature("class Job(Base, Mixin):");
        assert_eq!(python, vec!["Base".to_string(), "Mixin".to_string()]);
        let rust = rust_impl_relations("impl Reader for File {\n}\n");
        assert_eq!(rust, vec![("File".into(), vec!["Reader".into()])]);
    }

    #[test]
    fn parses_java_types_methods_and_fields() {
        let source = r#"
package com.example.cost;

import java.util.List;

public class CostService {
    private final CostMapper costMapper;

    public CostService(CostMapper costMapper) {
        this.costMapper = costMapper;
    }

    /** Calculate cost for one period. */
    public BigDecimal calculate(Long id) {
        return costMapper.selectById(id);
    }

    enum Status {
        OPEN,
        CLOSED
    }
}
"#;
        let parsed = parse_file("src/main/java/com/example/cost/CostService.java", source);
        assert_eq!(parsed.package_name.as_deref(), Some("com.example.cost"));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "CostService" && symbol.kind == "class"));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "calculate" && symbol.kind == "method" && symbol.container.as_deref() == Some("CostService")));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "costMapper" && symbol.kind == "field"));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "OPEN" && symbol.kind == "enumMember"));
        let method = parsed.symbols.iter().find(|symbol| symbol.name == "calculate").unwrap();
        assert!(method.doc.as_deref().unwrap_or_default().contains("Calculate cost"));
    }

    #[test]
    fn java_methods_with_trailing_comments_are_indexed() {
        let source = r#"
public class A {
    public void run() { // 说明
        helper();
    }

    int count(); // 接口里的声明

    A(String name) { // 构造
    }

    String url = "http://x"; void a() {}
}
"#;
        let parsed = parse_file("A.java", source);
        let find = |name: &str, kind: &str| {
            parsed
                .symbols
                .iter()
                .find(|symbol| symbol.name == name && symbol.kind == kind)
        };
        let run = find("run", "method").expect("run 应该被索引");
        assert_eq!((run.line, run.end_line), (3, 5));
        assert_eq!(run.signature, "public void run()");
        assert!(find("count", "method").is_some());
        assert!(find("A", "constructor").is_some());
    }

    #[test]
    fn java_methods_with_multiline_parameter_lists_are_indexed() {
        let source = r#"
public class Api {
    @PostMapping("/x")
    public Result<String> save(
            @RequestBody Dto dto,
            @RequestParam(value = "a") String a) {
        return ok();
    }

    private static final Map<String, Integer> CACHE = new HashMap<>(
            16);

    protected void run(int a,
                       int b)
            throws IOException {
        helper(a,
               b);
    }

    public abstract int count(
            String key);
}
"#;
        let parsed = parse_file("Api.java", source);
        let methods: Vec<(&str, u32, u32)> = parsed
            .symbols
            .iter()
            .filter(|symbol| symbol.kind == "method")
            .map(|symbol| (symbol.name.as_str(), symbol.line, symbol.end_line))
            .collect();
        assert_eq!(
            methods,
            vec![("save", 4, 8), ("run", 13, 18), ("count", 20, 21)],
            "{:?}",
            parsed.symbols
        );
    }

    #[test]
    fn call_lines_stay_correct_after_an_unterminated_quote() {
        // 第 2 行的 don't 会打开一个永远不闭合的引号，之后的调用行号不能少算。
        let source = "class A {\n    // don't panic\n    void f() {\n        target();\n    }\n}\n";
        let calls = collect_calls(source);
        assert!(calls.contains(&(4, "target".to_string())), "{calls:?}");
    }

    #[test]
    fn python_docstring_quote_runs_do_not_panic() {
        for source in ["def f():\n    \"\"\"\"\n", "def f():\n    '''''\n", "def f():\n    \"\"\"\"\"\"\n", "def f():\n    \"\"\"\"\"\"\"\n"] {
            let _ = parse_file("a.py", source);
        }
    }

    #[test]
    fn java_void_and_single_line_methods_are_indexed() {
        let source = r#"
class A {
    private final String name = "a";

    public void run() {
        if (ready) {
            load(name);
        } else {
            throw new IllegalStateException("bad state");
        }
        for (String item : items) {
            System.out.println(item);
        }
        synchronized (lock) {
            lock.notify();
        }
        Object locked = new Object(
            mapper, taskMapper, mock(Lock.class));
        if (done)
            return;
        else throw new IllegalStateException("done twice");
    }

    void load(String id) {
    }

    public String getName() { return name; }

    private A() {}
}
"#;
        let parsed = parse_file("src/A.java", source);
        let outline: Vec<(&str, &str, u32, u32)> = parsed
            .symbols
            .iter()
            .map(|symbol| (symbol.name.as_str(), symbol.kind.as_str(), symbol.line, symbol.end_line))
            .collect();
        assert_eq!(
            outline,
            vec![
                ("A", "class", 2, 30),
                ("name", "field", 3, 3),
                ("run", "method", 5, 22),
                ("load", "method", 24, 25),
                ("getName", "method", 27, 27),
                ("A", "constructor", 29, 29),
            ]
        );
        let get_name = parsed.symbols.iter().find(|symbol| symbol.name == "getName").unwrap();
        assert_eq!(get_name.signature, "public String getName()");
        assert_eq!(get_name.container.as_deref(), Some("A"));
    }

    #[test]
    fn joins_multiline_imports() {
        let source = "import {\n  loadOptions,\n  clearCaches as reset,\n} from \"@/utils/options\";\nimport type {\n  Option,\n} from '@/types'\nimport SideEffect from './side'\n\nexport default {\n  name: 'App',\n}\nexport default {\n  name: X,\n  props: { a },\n}\nimport { c } from './c'\n";
        let parsed = parse_file("src/App.vue", source);
        let imports: Vec<(&str, &str, Option<&str>)> = parsed
            .imports
            .iter()
            .map(|import| (import.name.as_str(), import.from.as_str(), import.alias.as_deref()))
            .collect();
        assert_eq!(
            imports,
            vec![
                ("loadOptions", "@/utils/options", None),
                ("clearCaches", "@/utils/options", Some("reset")),
                ("Option", "@/types", None),
                ("SideEffect", "./side", None),
                ("c", "./c", None),
            ]
        );
    }

    #[test]
    fn parses_typescript_imports_and_methods() {
        let source = r#"
import { UserService } from './userService'
import type { User } from '@/types'

export class UserPanel {
  private service: UserService

  loadUser(id: string): Promise<User> {
    return this.service.find(id)
  }
}

export const openPanel = (id: string) => {
  return id
}
"#;
        let parsed = parse_file("src/UserPanel.ts", source);
        assert!(parsed.imports.iter().any(|item| item.name == "UserService" && item.from == "./userService"));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "UserPanel" && symbol.kind == "class"));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "loadUser" && symbol.kind == "method" && symbol.container.as_deref() == Some("UserPanel")));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "openPanel" && symbol.kind == "function"));
    }

    #[test]
    fn parses_mybatis_xml_statements() {
        let source = r#"<?xml version="1.0"?>
<mapper namespace="com.example.CostMapper">
  <select id="selectById" resultType="Cost">
    select * from cost where id = #{id}
  </select>
  <update id="updateCost">
    update cost set amount = #{amount} where id = #{id}
  </update>
</mapper>"#;
        let parsed = parse_file("mapper/CostMapper.xml", source);
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "selectById" && symbol.container.as_deref() == Some("CostMapper")));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "updateCost" && symbol.kind == "statement"));
    }

    #[test]
    fn parses_sql_tables_and_views() {
        let source = "CREATE TABLE cost_item (id NUMBER);\nCREATE OR REPLACE VIEW v_cost AS SELECT * FROM cost_item;\n";
        let parsed = parse_file("ddl/cost.sql", source);
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "cost_item" && symbol.kind == "table"));
        assert!(parsed.symbols.iter().any(|symbol| symbol.name == "v_cost" && symbol.kind == "view"));
    }

    #[test]
    fn parses_python_classes_and_methods() {
        let source = "class CostService:\n    def calculate(self, value):\n        \"\"\"Compute cost.\"\"\"\n        return value\n";
        let parsed = parse_file("service.py", source);
        let class = parsed.symbols.iter().find(|symbol| symbol.name == "CostService").unwrap();
        assert_eq!(class.kind, "class");
        let method = parsed.symbols.iter().find(|symbol| symbol.name == "calculate").unwrap();
        assert_eq!(method.container.as_deref(), Some("CostService"));
        assert!(method.doc.as_deref().unwrap_or_default().contains("Compute cost"));
    }
}
