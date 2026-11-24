use std::path::Path;

pub fn language_for_path(path: &str) -> String {
    let name = Path::new(path)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(path);
    let ext = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let language = match ext.as_str() {
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "groovy" | "gradle" => "groovy",
        "ts" | "tsx" | "mts" | "cts" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "vue" => "vue",
        "svelte" => "svelte",
        "py" => "python",
        "go" => "go",
        "rs" => "rust",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "sql" => "sql",
        "xml" | "xsd" | "pom" => "xml",
        "md" | "markdown" => "markdown",
        "json" | "jsonc" => "json",
        "yml" | "yaml" => "yaml",
        "sh" | "bash" | "zsh" => "shellscript",
        "ps1" => "powershell",
        "css" => "css",
        "scss" => "scss",
        "less" => "less",
        "html" | "htm" => "html",
        "properties" => "properties",
        "ini" | "conf" => "ini",
        "toml" => "toml",
        "dockerfile" => "dockerfile",
        "proto" => "proto",
        "graphql" | "gql" => "graphql",
        "lua" => "lua",
        "php" => "php",
        "rb" => "ruby",
        "swift" => "swift",
        "scala" => "scala",
        "diff" | "patch" => "diff",
        _ => "plaintext",
    };
    if name == "Dockerfile" || name.ends_with(".dockerfile") {
        return "dockerfile".into();
    }
    if name == "Makefile" {
        return "makefile".into();
    }
    language.into()
}

pub fn is_symbol_source(path: &str) -> bool {
    let ext = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "java"
            | "kt"
            | "kts"
            | "groovy"
            | "gradle"
            | "ts"
            | "tsx"
            | "mts"
            | "cts"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "vue"
            | "svelte"
            | "py"
            | "go"
            | "rs"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "cs"
            | "sql"
            | "xml"
            | "xsd"
            | "md"
            | "markdown"
    )
}
