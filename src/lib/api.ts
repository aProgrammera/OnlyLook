import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type {
  AppCommand,
  AppState,
  CallHierarchy,
  DefinitionRequest,
  DirEntry,
  FileContent,
  GitBlameLine,
  GitBranch,
  GitCommitDetail,
  GitDiff,
  GitLogOptions,
  GitLogResult,
  GitStatus,
  GitTag,
  HoverRequest,
  HoverResult,
  IndexStatus,
  SearchOptions,
  SearchResult,
  SymbolInfo,
  SymbolLocation,
  TypeHierarchy,
  WorkspaceChangeEvent,
  WorkspaceInfo
} from '@shared/types'

export interface BootstrapResult {
  state: AppState
  current: WorkspaceInfo | null
  version: string
  initialPath: string | null
}

export interface ReferenceResult {
  word: string
  matches: SearchResult['matches']
  truncated: boolean
}

function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return invoke<T>(command, args)
}

export const api = {
  app: {
    bootstrap: () => call<BootstrapResult>('bootstrap')
  },
  workspace: {
    choose: () => call<WorkspaceInfo | null>('choose_workspace'),
    open: (path: string) => call<WorkspaceInfo>('open_workspace', { path }),
    openDropped: (path: string) =>
      call<{ workspace: WorkspaceInfo; file: string | null }>('open_dropped', { path }),
    refreshRepos: () => call<WorkspaceInfo | null>('refresh_repos'),
    listDir: (path: string) => call<DirEntry[]>('list_dir', { path }),
    readFile: (path: string) => call<FileContent>('read_file', { path }),
    reveal: (path: string) => call<void>('reveal', { path }),
  },
  files: {
    list: () => call<string[]>('list_files'),
    search: (requestId: number, options: SearchOptions) =>
      call<SearchResult>('search_files', { requestId, options }),
    cancelSearch: (requestId: number) => call<void>('cancel_search', { requestId })
  },
  symbols: {
    definition: (request: DefinitionRequest) =>
      call<SymbolLocation[]>('definition', { request }),
    hover: (request: HoverRequest) => call<HoverResult | null>('hover', { request }),
    document: (file: string) => call<SymbolInfo[]>('document_symbols', { file }),
    workspace: (query: string, limit = 100) =>
      call<SymbolInfo[]>('workspace_symbols', { query, limit }),
    references: (request: DefinitionRequest) =>
      call<ReferenceResult>('references', { request }),
    typeHierarchy: (request: DefinitionRequest) =>
      call<TypeHierarchy>('type_hierarchy', { request }),
    callHierarchy: (request: DefinitionRequest) =>
      call<CallHierarchy>('call_hierarchy', { request })
  },
  git: {
    status: (repoRoot: string) => call<GitStatus>('git_status', { repoRoot }),
    log: (options: GitLogOptions) => call<GitLogResult>('git_log', { options }),
    commit: (repoRoot: string, hash: string) =>
      call<GitCommitDetail>('git_commit', { repoRoot, hash }),
    workingDiff: (
      repoRoot: string,
      path: string,
      staged: boolean,
      origPath?: string,
      status?: string
    ) =>
      call<GitDiff>('git_working_diff', {
        repoRoot,
        path,
        staged,
        origPath: origPath ?? null,
        status: status ?? null
      }),
    commitDiff: (
      repoRoot: string,
      hash: string,
      path: string,
      origPath?: string,
      status?: string
    ) =>
      call<GitDiff>('git_commit_diff', {
        repoRoot,
        hash,
        path,
        origPath: origPath ?? null,
        status: status ?? null
      }),
    branches: (repoRoot: string) => call<GitBranch[]>('git_branches', { repoRoot }),
    tags: (repoRoot: string) => call<GitTag[]>('git_tags', { repoRoot }),
    blame: (repoRoot: string, path: string) =>
      call<GitBlameLine[]>('git_blame', { repoRoot, path }),
    fileAtRev: (repoRoot: string, rev: string, path: string) =>
      call<FileContent>('git_file_at_rev', { repoRoot, rev, path })
  }
}

export const events = {
  onCommand: (callback: (command: AppCommand) => void): Promise<UnlistenFn> =>
    listen<AppCommand>('app:command', (event) => callback(event.payload)),
  onWorkspaceChanged: (callback: (event: WorkspaceChangeEvent) => void): Promise<UnlistenFn> =>
    listen<WorkspaceChangeEvent>('workspace:changed', (event) => callback(event.payload)),
  onGitChanged: (callback: (event: { roots: string[] }) => void): Promise<UnlistenFn> =>
    listen<{ roots: string[] }>('git:changed', (event) => callback(event.payload)),
  onIndexStatus: (callback: (status: IndexStatus) => void): Promise<UnlistenFn> =>
    listen<IndexStatus>('index:status', (event) => callback(event.payload)),
  onWatchError: (callback: (message: string) => void): Promise<UnlistenFn> =>
    listen<string>('workspace:watch-error', (event) => callback(event.payload))
}
