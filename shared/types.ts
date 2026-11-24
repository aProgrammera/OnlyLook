export type AppMode = 'code' | 'git' | 'db'
export type DbKind = 'mysql' | 'oracle'

export interface DbConnection {
  id: string
  name: string
  kind: DbKind
  host: string
  port: number
  user: string
  database: string
}

export interface DbTable {
  name: string
  kind: 'table' | 'view'
}

export interface DbColumn {
  name: string
  dataType: string
  nullable: boolean
}

export interface DbQueryResult {
  columns: string[]
  rows: unknown[][]
  elapsedMs: number
  truncated: boolean
  /** 结果有稳定顺序时翻页不会串行。没有时界面标明。 */
  ordered: boolean
}

export type GitTab = 'history' | 'changes'

export interface RecentWorkspace {
  path: string
  name: string
  openedAt: number
}

export interface RepoInfo {
  root: string
  relPath: string
  name: string
  branch: string | null
  detached: boolean
  head: string | null
  upstream: string | null
  ahead: number
  behind: number
  changeCount: number
}

export interface WorkspaceInfo {
  path: string
  name: string
  repos: RepoInfo[]
  statuses?: GitStatus[]
}

export interface AppState {
  recent: RecentWorkspace[]
  lastWorkspace: string | null
}

export interface DirEntry {
  name: string
  path: string
  isDir: boolean
  size: number
  mtimeMs: number
  symlink: boolean
}

export interface FileContent {
  path: string
  content: string
  size: number
  mtimeMs: number
  language: string
  isBinary: boolean
  truncated: boolean
  revision?: string
  revisionLabel?: string
}

export interface SearchOptions {
  query: string
  caseSensitive: boolean
  wholeWord: boolean
  regex: boolean
  include: string
  exclude: string
}

export interface SearchMatch {
  file: string
  line: number
  column: number
  endColumn: number
  text: string
  textOffset: number
  matchText: string
}

export interface SearchResult {
  matches: SearchMatch[]
  fileCount: number
  truncated: boolean
  elapsedMs: number
  error: string | null
}

export type SymbolKind =
  | 'file'
  | 'package'
  | 'module'
  | 'class'
  | 'interface'
  | 'enum'
  | 'enumMember'
  | 'record'
  | 'annotation'
  | 'method'
  | 'function'
  | 'constructor'
  | 'field'
  | 'property'
  | 'variable'
  | 'constant'
  | 'type'
  | 'component'
  | 'table'
  | 'view'
  | 'procedure'
  | 'statement'
  | 'heading'
  | 'other'

export interface SymbolInfo {
  id: string
  name: string
  kind: SymbolKind
  file: string
  line: number
  column: number
  endLine: number
  endColumn: number
  container?: string
  signature: string
  doc?: string
  language: string
  packageName?: string
  depth: number
}

export interface SymbolLocation {
  file: string
  line: number
  column: number
  endLine: number
  endColumn: number
  preview: string
  kind: SymbolKind
  container?: string
  signature?: string
}

export interface TypeHierarchy {
  name: string
  supers: SymbolLocation[]
  subs: SymbolLocation[]
}

export interface CallHierarchy {
  name: string
  callers: SymbolLocation[]
  callees: SymbolLocation[]
}

export interface DbForeignKey {
  column: string
  refTable: string
  refColumn: string
}

export interface DefinitionRequest {
  file: string
  line: number
  column: number
  word: string
  lineText: string
  receiver?: string
}

export interface HoverRequest extends DefinitionRequest {}

export interface HoverResult {
  contents: string[]
  range: { startLine: number; startColumn: number; endLine: number; endColumn: number } | null
}

export interface IndexStatus {
  phase: 'idle' | 'scanning' | 'indexing' | 'ready' | 'error'
  filesTotal: number
  filesDone: number
  symbols: number
  truncated: boolean
  error: string | null
}

export interface GitRef {
  name: string
  type: 'branch' | 'remote' | 'tag' | 'head' | 'other'
  current?: boolean
}

export interface GitCommit {
  hash: string
  shortHash: string
  parents: string[]
  author: string
  authorEmail: string
  date: string
  subject: string
  refs: GitRef[]
}

export interface GitChangedFile {
  path: string
  origPath?: string
  status: string
  additions: number
  deletions: number
  binary: boolean
}

export interface GitCommitDetail extends GitCommit {
  body: string
  committer: string
  committerEmail: string
  committerDate: string
  files: GitChangedFile[]
  insertions: number
  deletions: number
  isMerge: boolean
  isRoot: boolean
}

export interface GitStatusFile {
  path: string
  origPath?: string
  indexStatus: string
  workStatus: string
  status: string
  kind: 'staged' | 'unstaged' | 'untracked' | 'conflicted'
}

export interface GitStatus {
  root: string
  branch: string | null
  detached: boolean
  head: string | null
  upstream: string | null
  ahead: number
  behind: number
  files: GitStatusFile[]
  staged: GitStatusFile[]
  unstaged: GitStatusFile[]
  untracked: GitStatusFile[]
  conflicted: GitStatusFile[]
  clean: boolean
}

export interface GitBranch {
  name: string
  fullName: string
  remote: boolean
  current: boolean
  upstream: string | null
  date: string
  subject: string
  hash: string
}

export interface GitTag {
  name: string
  hash: string
  date: string
  subject: string
}

export interface GitDiff {
  path: string
  origPath?: string
  oldContent: string
  newContent: string
  language: string
  binary: boolean
  truncated: boolean
  additions: number
  deletions: number
  status: string
  oldLabel: string
  newLabel: string
  mode: 'working' | 'staged' | 'commit'
  revision?: string
}

export interface GitBlameLine {
  line: number
  hash: string
  shortHash: string
  author: string
  authorEmail: string
  date: string
  summary: string
}

export interface GitLogOptions {
  repoRoot: string
  scope: string | null
  all: boolean
  skip: number
  limit: number
  search: string
  file: string | null
  line?: number | null
  endLine?: number | null
}

export interface GitLogResult {
  commits: GitCommit[]
  hasMore: boolean
}

export interface GitScope {
  kind: 'branch' | 'all' | 'tag' | 'file' | 'line'
  value: string | null
  label: string
  line?: number
  endLine?: number
}

export interface WorkspaceChangeEvent {
  paths: string[]
  gitRoots: string[]
  treeChanged: boolean
}

export interface AppCommand {
  command: string
  payload?: unknown
}

export interface CommandDescriptor {
  id: string
  title: string
  category: string
  shortcut?: string
  keywords?: string
  when?: 'always' | 'file' | 'git' | 'workspace'
}
