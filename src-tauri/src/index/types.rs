#[derive(Debug, Clone)]
pub struct ParsedSymbol {
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub container: Option<String>,
    pub signature: String,
    pub doc: Option<String>,
    pub depth: u32,
}

#[derive(Debug, Clone)]
pub struct ParsedImport {
    pub name: String,
    pub from: String,
    pub alias: Option<String>,
    pub is_static: bool,
    pub is_namespace: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedFile {
    pub language: String,
    pub package_name: Option<String>,
    pub imports: Vec<ParsedImport>,
    pub symbols: Vec<ParsedSymbol>,
    /// 类型名 → 它直接继承或实现的类型名。只存简单名，解析时再对上文件。
    pub relations: Vec<(String, Vec<String>)>,
    /// 这一文件里的调用：行号和被调名字。调用上下级直接查它，不再扫整个工作区。
    pub calls: Vec<(u32, String)>,
}
