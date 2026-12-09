import { create } from 'zustand'
import type {
  GitBranch,
  GitChangedFile,
  GitCommit,
  GitCommitDetail,
  GitDiff,
  GitScope,
  GitStatus,
  GitStatusFile,
  GitTab,
  GitTag,
  RepoInfo
} from '@shared/types'
import { api } from '@/lib/api'
import { buildGraph, type GraphResult } from '@/lib/graph'
import { loadJson, saveJson } from '@/lib/persist'
import { basename, repoFilePath, repoForFile, workspacePathForRepoFile } from '@/lib/path'
import { useUiStore } from './ui'
import { useEditorStore } from './editor'
import { useWorkspaceStore } from './workspace'

interface GitState {
  repoRoot: string | null
  gitTab: GitTab
  scope: GitScope
  commits: GitCommit[]
  graph: GraphResult
  hasMore: boolean
  loading: boolean
  loadingMore: boolean
  error: string | null
  branches: GitBranch[]
  tags: GitTag[]
  refsFilter: string
  selectedHash: string | null
  detail: GitCommitDetail | null
  detailLoading: boolean
  selectedCommitFile: GitChangedFile | null
  selectedWorkingFile: GitStatusFile | null
  diff: GitDiff | null
  diffLoading: boolean
  diffMode: 'split' | 'inline'
  ignoreWhitespace: boolean
  fileHistoryPath: string | null
  commitSearch: string
  logRoot: string | null
  refsOpen: boolean
  listOpen: boolean
  resetForWorkspace: () => void
  ensureRepo: (preferredPath?: string | null) => void
  setRepo: (root: string) => Promise<void>
  loadRefs: () => Promise<void>
  loadLog: (reset: boolean) => Promise<void>
  loadMore: () => Promise<void>
  setScope: (scope: GitScope) => Promise<void>
  setGitTab: (tab: GitTab) => void
  selectCommit: (hash: string) => Promise<void>
  selectCommitFile: (file: GitChangedFile) => Promise<void>
  selectWorkingFile: (file: GitStatusFile) => Promise<void>
  clearWorkingSelection: () => void
  setDiffMode: (mode: 'split' | 'inline') => void
  setIgnoreWhitespace: (value: boolean) => void
  setRefsFilter: (value: string) => void
  setCommitSearch: (value: string) => void
  toggleRefs: () => void
  toggleList: () => void
  searchCommits: () => Promise<void>
  openFileHistory: (path: string) => Promise<void>
  peekHistory: (path: string, line?: number, endLine?: number) => Promise<void>
  openLineHistory: (path: string, line: number, endLine?: number) => Promise<void>
  openFileHistoryForCurrent: () => Promise<void>
  clearFileHistory: () => Promise<void>
  refresh: () => Promise<void>
  refreshLight: () => Promise<void>
}

const ALL_SCOPE: GitScope = { kind: 'all', value: null, label: '全部分支' }
let peekSerial = 0
let workingDiffRequestId = 0
const LIGHT_REFRESH_DELAY = 350
let lightRefresh: Promise<void> | null = null

interface SavedGitView {
  scope: GitScope
  selectedHash: string | null
}

function viewKey(root: string): string {
  return `glance:git:view:${root}`
}

function rememberView(): void {
  const state = useGitStore.getState()
  if (!state.repoRoot) return
  saveJson(viewKey(state.repoRoot), {
    scope: state.scope,
    selectedHash: state.selectedHash
  } satisfies SavedGitView)
}

function emptyGraph(): GraphResult {
  return { rows: [], maxLanes: 1 }
}

// 每次加载递增；结果回来时序号已变，说明用户已切到别的范围或仓库，过期结果一律丢弃。
let logRequestId = 0
// setRepo 内部有多段 await，切仓库后旧仓库的恢复逻辑不能继续往新仓库上套。
let repoRequestId = 0

function statusFor(repoRoot: string | null): GitStatus | null {
  if (!repoRoot) return null
  return useWorkspaceStore.getState().statuses[repoRoot] ?? null
}

function repoForRoot(repoRoot: string | null): RepoInfo | null {
  if (!repoRoot) return null
  return useWorkspaceStore.getState().repos.find((repo) => repo.root === repoRoot) ?? null
}

function firstWorkingFile(status: GitStatus | null): GitStatusFile | null {
  if (!status) return null
  return (
    status.staged[0] ??
    status.unstaged[0] ??
    status.untracked[0] ??
    status.conflicted[0] ??
    null
  )
}

export const useGitStore = create<GitState>((set, get) => ({
  repoRoot: null,
  gitTab: 'history',
  scope: ALL_SCOPE,
  commits: [],
  graph: emptyGraph(),
  hasMore: false,
  loading: false,
  loadingMore: false,
  error: null,
  branches: [],
  tags: [],
  refsFilter: '',
  selectedHash: null,
  detail: null,
  detailLoading: false,
  selectedCommitFile: null,
  selectedWorkingFile: null,
  diff: null,
  diffLoading: false,
  diffMode: 'split',
  ignoreWhitespace: false,
  fileHistoryPath: null,
  commitSearch: '',
  logRoot: null,
  refsOpen: loadJson('glance:gitRefsOpen', true),
  listOpen: loadJson('glance:gitListOpen', true),
  toggleRefs: () => {
    const next = !get().refsOpen
    set({ refsOpen: next })
    saveJson('glance:gitRefsOpen', next)
  },
  toggleList: () => {
    const next = !get().listOpen
    set({ listOpen: next })
    saveJson('glance:gitListOpen', next)
  },
  resetForWorkspace: () => {
    repoRequestId += 1
    gitStale = false
    set({
      repoRoot: null,
      gitTab: 'history',
      scope: ALL_SCOPE,
      commits: [],
      graph: emptyGraph(),
      hasMore: false,
      loading: false,
      error: null,
      branches: [],
      tags: [],
      refsFilter: '',
      selectedHash: null,
      detail: null,
      selectedCommitFile: null,
      selectedWorkingFile: null,
      diff: null,
      fileHistoryPath: null,
      commitSearch: ''
    })
  },
  ensureRepo: (preferredPath) => {
    const state = useWorkspaceStore.getState()
    const repos = state.repos
    if (!repos.length) {
      set({ repoRoot: null })
      return
    }
    const current = get().repoRoot
    if (current && repos.some((repo) => repo.root === current)) return
    const fromFile = preferredPath ? repoForFile(repos, preferredPath) : null
    const withChanges = repos.find(
      (repo) => (state.statuses[repo.root]?.files.length ?? repo.changeCount) > 0
    )
    const next = fromFile ?? withChanges ?? repos[0]
    void get().setRepo(next.root)
  },
  setRepo: async (root) => {
    const request = ++repoRequestId
    const repo = repoForRoot(root)
    const status = statusFor(root)
    const branch = status?.branch ?? repo?.branch ?? null
    // 空仓库（还没有任何提交）没有 HEAD，按分支查日志会直接报 fatal。
    const hasHead = Boolean(status?.head ?? repo?.head)
    const saved = loadJson<SavedGitView | null>(viewKey(root), null)
    // 文件历史和行历史依赖额外的文件路径，暂不恢复；其余引用在加载后校验。
    const restored =
      saved?.scope &&
      (saved.scope.kind === 'all' || saved.scope.kind === 'branch' || saved.scope.kind === 'tag')
        ? saved.scope
        : null
    const scope: GitScope =
      restored ?? (branch && hasHead ? { kind: 'branch', value: branch, label: branch } : ALL_SCOPE)
    set({
      repoRoot: root,
      scope,
      fileHistoryPath: null,
      commits: [],
      graph: emptyGraph(),
      selectedHash: saved?.selectedHash ?? null,
      detail: null,
      selectedCommitFile: null,
      selectedWorkingFile: null,
      diff: null,
      commitSearch: '',
      logRoot: root,
      error: null
    })
    await get().loadRefs()
    if (request !== repoRequestId || get().repoRoot !== root) return
    // 保存的分支可能已经被删除，回退到全部分支。
    const current = get().scope
    if (
      (current.kind === 'branch' && !get().branches.some((item) => item.name === current.value)) ||
      (current.kind === 'tag' && !get().tags.some((item) => item.name === current.value))
    ) {
      set({ scope: ALL_SCOPE })
    }
    await get().loadLog(true)
    if (request !== repoRequestId || get().repoRoot !== root) return
    if (saved?.selectedHash) {
      const found = get().commits.some((commit) => commit.hash === saved.selectedHash)
      const target = found ? saved.selectedHash : get().commits[0]?.hash
      if (target) void get().selectCommit(target)
    }
    if (get().gitTab === 'changes') {
      const working = firstWorkingFile(statusFor(root))
      if (working) void get().selectWorkingFile(working)
    }
  },
  loadRefs: async () => {
    const root = get().repoRoot
    if (!root) return
    try {
      const [branches, tags] = await Promise.all([
        api.git.branches(root),
        api.git.tags(root)
      ])
      if (get().repoRoot !== root) return
      set({ branches, tags })
    } catch (error) {
      if (get().repoRoot !== root) return
      set({ error: error instanceof Error ? error.message : String(error) })
    }
  },
  loadLog: async (reset) => {
    const state = get()
    const { repoRoot: root, scope, fileHistoryPath } = state
    if (!root) return
    const skip = reset ? 0 : state.commits.length
    const limit = 400
    const request = ++logRequestId
    // 只认用户当前想看的那一次：已有更新的请求，或仓库、范围、文件历史已经变了。
    const outdated = () => {
      if (request !== logRequestId) return true
      const live = get()
      const moved =
        live.repoRoot !== root ||
        live.scope !== scope ||
        live.fileHistoryPath !== fileHistoryPath
      // 没有更新的请求接手，加载状态得在这里收尾，否则会一直转圈。
      if (moved) set({ loading: false, loadingMore: false })
      return moved
    }
    set(
      reset
        ? { loading: true, logRoot: root, error: null }
        : { loadingMore: true, error: null }
    )
    try {
      const result = await api.git.log({
        repoRoot: root,
        scope: scope.kind === 'branch' || scope.kind === 'tag' ? scope.value : null,
        all: scope.kind === 'all',
        skip,
        limit,
        search: state.commitSearch,
        file: fileHistoryPath,
        line: scope.kind === 'line' ? scope.line ?? null : null,
        endLine: scope.kind === 'line' ? scope.endLine ?? scope.line ?? null : null
      })
      if (outdated()) return
      const commits = reset ? result.commits : [...get().commits, ...result.commits]
      set({
        commits,
        graph: buildGraph(commits),
        hasMore: result.hasMore,
        loading: false,
        loadingMore: false
      })
      if (reset && get().gitTab === 'history' && !get().selectedHash && commits.length) {
        void get().selectCommit(commits[0].hash)
      }
    } catch (error) {
      if (outdated()) return
      set({
        loading: false,
        loadingMore: false,
        error: error instanceof Error ? error.message : String(error)
      })
    }
  },
  loadMore: async () => {
    const state = get()
    if (!state.hasMore || state.loading || state.loadingMore) return
    await get().loadLog(false)
  },
  setScope: async (scope) => {
    set({ scope, fileHistoryPath: null, selectedHash: null, detail: null, selectedCommitFile: null })
    rememberView()
    await get().loadLog(true)
  },
  setGitTab: (gitTab) => {
    set({ gitTab })
    if (gitTab === 'changes') {
      const working = firstWorkingFile(statusFor(get().repoRoot))
      if (working) void get().selectWorkingFile(working)
    } else if (get().commits.length && !get().selectedHash) {
      void get().selectCommit(get().commits[0].hash)
    }
  },
  selectCommit: async (hash) => {
    const root = get().repoRoot
    if (!root) return
    // 详情回来时用户可能已切到别的提交，只认当前选中的那一次。
    const current = () => get().repoRoot === root && get().selectedHash === hash
    set({
      selectedHash: hash,
      detailLoading: true,
      detail: null,
      selectedCommitFile: null,
      diff: null
    })
    rememberView()
    try {
      const detail = await api.git.commit(root, hash)
      if (!current()) return
      set({ detail, detailLoading: false })
      const first = detail.files[0]
      if (first) void get().selectCommitFile(first)
    } catch (error) {
      if (!current()) return
      set({ detailLoading: false, error: error instanceof Error ? error.message : String(error) })
    }
  },
  selectCommitFile: async (file) => {
    const state = get()
    const root = state.repoRoot
    const hash = state.selectedHash
    if (!root || !hash) return
    const current = () =>
      get().repoRoot === root &&
      get().selectedHash === hash &&
      get().selectedCommitFile?.path === file.path
    set({ selectedCommitFile: file, diffLoading: true, diff: null, selectedWorkingFile: null })
    try {
      const diff = await api.git.commitDiff(root, hash, file.path, file.origPath, file.status)
      if (!current()) return
      set({ diff, diffLoading: false })
    } catch (error) {
      if (!current()) return
      set({ diffLoading: false, error: error instanceof Error ? error.message : String(error) })
    }
  },
  selectWorkingFile: async (file) => {
    const root = get().repoRoot
    if (!root) return
    const staged = file.kind === 'staged'
    const before = get()
    // 状态刷新会重新选中当前文件：已有 diff 时静默重取，请求回来再替换，不清空也不转圈，滚动位置才不会丢。
    const silent =
      before.diff !== null &&
      before.selectedWorkingFile?.path === file.path &&
      before.selectedWorkingFile.kind === file.kind
    const request = ++workingDiffRequestId
    // 同一个文件可能同时出现在已暂存和未暂存两组，路径相同也要分清是哪一次请求。
    const current = () => get().repoRoot === root && request === workingDiffRequestId
    set(
      silent
        ? { selectedWorkingFile: file, selectedCommitFile: null }
        : { selectedWorkingFile: file, selectedCommitFile: null, diffLoading: true, diff: null }
    )
    try {
      const diff = await api.git.workingDiff(root, file.path, staged, file.origPath, file.status)
      if (!current()) return
      set({ diff, diffLoading: false })
    } catch (error) {
      if (!current()) return
      // 静默刷新失败时继续显示旧 diff，文件若已被还原，紧随其后的状态刷新会把它移出列表。
      if (silent) return
      set({ diffLoading: false, error: error instanceof Error ? error.message : String(error) })
    }
  },
  setDiffMode: (diffMode) => set({ diffMode }),
  clearWorkingSelection: () => {
    workingDiffRequestId += 1
    set({ selectedWorkingFile: null, diff: null, diffLoading: false, error: null })
  },
  setIgnoreWhitespace: (ignoreWhitespace) => set({ ignoreWhitespace }),
  setRefsFilter: (refsFilter) => set({ refsFilter }),
  setCommitSearch: (commitSearch) => set({ commitSearch }),
  searchCommits: async () => {
    set({ selectedHash: null, detail: null, selectedCommitFile: null })
    await get().loadLog(true)
  },
  openFileHistory: async (path) => {
    const request = ++repoRequestId
    const workspace = useWorkspaceStore.getState()
    if (!workspace.workspace) return
    const repo = repoForFile(workspace.repos, path)
    if (!repo) {
      useUiStore.getState().showToast('该文件不在 Git 仓库中', 'error')
      return
    }
    const repoRel = repoFilePath(repo, path)
    if (!repoRel) return
    set({
      repoRoot: repo.root,
      gitTab: 'history',
      scope: { kind: 'file', value: repoRel, label: path },
      fileHistoryPath: repoRel,
      selectedHash: null,
      detail: null,
      selectedCommitFile: null,
      diff: null,
      commitSearch: '',
      logRoot: repo.root,
      error: null
    })
    await get().loadRefs()
    if (request !== repoRequestId || get().repoRoot !== repo.root) return
    await get().loadLog(true)
  },
  peekHistory: async (path, line, endLine) => {
    const workspace = useWorkspaceStore.getState()
    const ui = useUiStore.getState()
    if (!workspace.workspace) return
    const repo = repoForFile(workspace.repos, path)
    if (!repo) {
      ui.showToast('该文件不在 Git 仓库中', 'error')
      return
    }
    const repoRel = repoFilePath(repo, path)
    if (!repoRel) return
    const ranged = line != null
    const title =
      ranged && endLine && endLine !== line
        ? `${basename(path)} · 第 ${line}–${endLine} 行`
        : ranged
          ? `${basename(path)} · 第 ${line} 行`
          : basename(path)
    const serial = ++peekSerial
    ui.openHistory({ title, path, repoRoot: repo.root, repoPath: repoRel })
    try {
      const result = await api.git.log({
        repoRoot: repo.root,
        scope: null,
        all: false,
        skip: 0,
        limit: 40,
        search: '',
        file: repoRel,
        line: ranged ? line : null,
        endLine: ranged ? endLine ?? line : null
      })
      if (serial !== peekSerial) return
      useUiStore.getState().showHistory(result.commits)
    } catch (error) {
      if (serial !== peekSerial) return
      useUiStore.getState().failHistory(error instanceof Error ? error.message : String(error))
    }
  },
  openLineHistory: async (path, line, endLine) => {
    const request = ++repoRequestId
    const workspace = useWorkspaceStore.getState()
    if (!workspace.workspace) return
    const repo = repoForFile(workspace.repos, path)
    if (!repo) {
      useUiStore.getState().showToast('该文件不在 Git 仓库中', 'error')
      return
    }
    const repoRel = repoFilePath(repo, path)
    if (!repoRel) return
    set({
      repoRoot: repo.root,
      gitTab: 'history',
      scope: {
        kind: 'line',
        value: repoRel,
        label:
          endLine && endLine !== line
            ? `${basename(path)} · 第 ${line}–${endLine} 行`
            : `${basename(path)} · 第 ${line} 行`,
        line,
        endLine: endLine && endLine !== line ? endLine : line
      },
      fileHistoryPath: repoRel,
      selectedHash: null,
      detail: null,
      selectedCommitFile: null,
      selectedWorkingFile: null,
      diff: null,
      commitSearch: '',
      logRoot: repo.root,
      error: null
    })
    await get().loadRefs()
    if (request !== repoRequestId || get().repoRoot !== repo.root) return
    await get().loadLog(true)
  },
  openFileHistoryForCurrent: async () => {
    const { repoRoot, fileHistoryPath } = get()
    if (!repoRoot || !fileHistoryPath) return
    const repo = useWorkspaceStore.getState().repos.find((item) => item.root === repoRoot)
    const path = repo ? workspacePathForRepoFile(repo, fileHistoryPath) : null
    if (path) await get().openFileHistory(path)
  },
  clearFileHistory: async () => {
    const repo = repoForRoot(get().repoRoot)
    const branch = statusFor(get().repoRoot)?.branch ?? repo?.branch ?? null
    const scope: GitScope = branch
      ? { kind: 'branch', value: branch, label: branch }
      : ALL_SCOPE
    set({ scope, fileHistoryPath: null, selectedHash: null, detail: null, selectedCommitFile: null })
    await get().loadLog(true)
  },
  refresh: async () => {
    const root = get().repoRoot
    if (!root) {
      get().ensureRepo()
      return
    }
    await useWorkspaceStore.getState().refreshStatuses()
    await get().loadRefs()
    await get().loadLog(true)
  },
  // 短时间内的多次 .git 变化（一次提交会连写 index、HEAD、refs）合并成一次重载。
  refreshLight: () => {
    lightRefresh ??= new Promise<void>((resolve) => {
      setTimeout(() => {
        lightRefresh = null
        void (async () => {
          const root = get().repoRoot
          if (!root) return
          await get().loadRefs()
          if (get().gitTab === 'history') await get().loadLog(true)
        })().finally(resolve)
      }, LIGHT_REFRESH_DELAY)
    })
    return lightRefresh
  }
}))

// 代码视图下发生的 .git 变化没有刷新分支和提交列表，切到 Git 视图时需要补一次。
let gitStale = false

export function markGitStale(): void {
  gitStale = true
}

export function takeGitStale(): boolean {
  const stale = gitStale
  gitStale = false
  return stale
}

export function repoOf(repoRoot: string | null): RepoInfo | null {
  return repoForRoot(repoRoot)
}

export function openFileAtRevision(repo: RepoInfo, hash: string, path: string, line = 1): void {
  const workspace = useWorkspaceStore.getState().workspace
  if (!workspace) return
  const workspacePath = workspacePathForRepoFile(repo, path)
  if (!workspacePath) return
  useEditorStore.getState().openFile(workspacePath, {
    revision: hash,
    repoRoot: repo.root,
    repoPath: path,
    line,
    column: 1,
    pin: true
  })
}

export function openWorkingFile(repo: RepoInfo, path: string): void {
  const workspace = useWorkspaceStore.getState().workspace
  if (!workspace) return
  const workspacePath = workspacePathForRepoFile(repo, path)
  if (!workspacePath) return
  useEditorStore.getState().openFile(workspacePath, { pin: true })
}
