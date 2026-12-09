import { create } from 'zustand'
import type {
  GitStatus,
  IndexStatus,
  RecentWorkspace,
  RepoInfo,
  WorkspaceChangeEvent,
  WorkspaceInfo
} from '@shared/types'
import { api } from '@/lib/api'
import { setWorkspaceRoot } from '@/lib/path'
import { useUiStore } from './ui'

interface WorkspaceState {
  workspace: WorkspaceInfo | null
  recent: RecentWorkspace[]
  lastWorkspace: string | null
  fileList: string[]
  fileListLoaded: boolean
  indexStatus: IndexStatus
  repos: RepoInfo[]
  statuses: Record<string, GitStatus>
  treeVersion: number
  loading: boolean
  bootstrapped: boolean
  error: string | null
  pendingFile: string | null
  bootstrap: () => Promise<void>
  openWorkspace: (path: string) => Promise<boolean>
  chooseWorkspace: () => Promise<boolean>
  applyWorkspace: (info: WorkspaceInfo) => void
  loadFiles: () => Promise<void>
  refreshRepos: () => Promise<void>
  refreshStatuses: (roots?: string[]) => Promise<void>
  onFsChanged: (event: WorkspaceChangeEvent) => void
  scheduleStatusRefresh: (roots: string[]) => void
  flushStatusRefresh: () => void
  setIndexStatus: (status: IndexStatus) => void
  clearPendingFile: () => void
  reset: () => void
}

const STATUS_REFRESH_DELAY = 260
let statusRefreshTimer: ReturnType<typeof setTimeout> | null = null
// 合并窗口内累积的待刷新仓库；窗口不可见时一直保留，等重新可见再统一补刷新。
const pendingStatusRoots = new Set<string>()
// 工作区每切换一次就递增：旧工作区在途的文件清单、仓库列表回来时据此作废。
let workspaceGeneration = 0
// 每个仓库只认最新一次状态请求，乱序回来的旧结果不覆盖新的。
let statusRequestId = 0
const latestStatusRequest = new Map<string, number>()

function windowHidden(): boolean {
  return typeof document !== 'undefined' && document.visibilityState === 'hidden'
}

function cancelStatusRefresh(): void {
  if (statusRefreshTimer) clearTimeout(statusRefreshTimer)
  statusRefreshTimer = null
  pendingStatusRoots.clear()
}

// 后端为了让大仓库更快打开，不再同步返回完整 git status；缺失时前端异步补读。
function needsStatuses(info: WorkspaceInfo): boolean {
  return info.repos.length > 0 && !info.statuses?.length
}

function repoWithStatus(repo: RepoInfo, status: GitStatus): RepoInfo {
  return {
    ...repo,
    branch: status.branch,
    detached: status.detached,
    head: status.head,
    upstream: status.upstream,
    ahead: status.ahead,
    behind: status.behind,
    changeCount: status.files.length
  }
}

export const useWorkspaceStore = create<WorkspaceState>((set, get) => ({
  workspace: null,
  recent: [],
  lastWorkspace: null,
  fileList: [],
  fileListLoaded: false,
  indexStatus: {
    phase: 'idle',
    filesTotal: 0,
    filesDone: 0,
    symbols: 0,
    truncated: false,
    error: null
  },
  repos: [],
  statuses: {},
  treeVersion: 0,
  loading: false,
  bootstrapped: false,
  error: null,
  pendingFile: null,
  bootstrap: async () => {
    try {
      const result = await api.app.bootstrap()
      set({
        recent: result.state.recent,
        lastWorkspace: result.state.lastWorkspace
      })
      if (result.current) {
        get().applyWorkspace(result.current)
      } else if (result.initialPath) {
        try {
          const dropped = await api.workspace.openDropped(result.initialPath)
          get().applyWorkspace(dropped.workspace)
          set({ bootstrapped: true, pendingFile: dropped.file })
        } catch (error) {
          set({
            bootstrapped: true,
            error: error instanceof Error ? error.message : String(error)
          })
        }
      } else if (result.state.lastWorkspace) {
        const ok = await get().openWorkspace(result.state.lastWorkspace)
        if (!ok) set({ bootstrapped: true })
      } else {
        set({ bootstrapped: true })
      }
    } catch (error) {
      set({
        bootstrapped: true,
        error: error instanceof Error ? error.message : String(error)
      })
    }
  },
  openWorkspace: async (path) => {
    set({ loading: true, error: null })
    try {
      const info = await api.workspace.open(path)
      get().applyWorkspace(info)
      set({ loading: false, bootstrapped: true })
      return true
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error)
      set({ loading: false, error: message, bootstrapped: true })
      useUiStore.getState().showToast(message, 'error')
      return false
    }
  },
  chooseWorkspace: async () => {
    try {
      const info = await api.workspace.choose()
      if (!info) return false
      get().applyWorkspace(info)
      set({ bootstrapped: true })
      return true
    } catch (error) {
      useUiStore.getState().showToast(error instanceof Error ? error.message : String(error), 'error')
      return false
    }
  },
  applyWorkspace: (info) => {
    workspaceGeneration += 1
    latestStatusRequest.clear()
    cancelStatusRefresh()
    setWorkspaceRoot(info.path)
    set({
      workspace: info,
      repos: info.repos,
      statuses: Object.fromEntries((info.statuses ?? []).map((status) => [status.root, status])),
      fileList: [],
      fileListLoaded: false,
      error: null,
      bootstrapped: true
    })
    useUiStore.getState().resetSearchForWorkspace()
    const data = get().recent.filter((item) => item.path !== info.path)
    set({
      recent: [
        { path: info.path, name: info.name, openedAt: Date.now() },
        ...data
      ].slice(0, 12),
      lastWorkspace: info.path
    })
    if (needsStatuses(info)) void get().refreshStatuses()
  },
  loadFiles: async () => {
    const generation = workspaceGeneration
    try {
      const files = await api.files.list()
      if (generation !== workspaceGeneration) return
      set({ fileList: files, fileListLoaded: true })
    } catch {
      if (generation !== workspaceGeneration) return
      // The workspace can still be browsed through the tree.
      set({ fileListLoaded: true })
    }
  },
  refreshRepos: async () => {
    const generation = workspaceGeneration
    try {
      const info = await api.workspace.refreshRepos()
      if (!info || generation !== workspaceGeneration) return
      if (needsStatuses(info)) {
        // 轻量的仓库信息没有状态：先沿用已有的状态和计数，避免界面闪回「0 个改动」，随后补读。
        const previous = get()
        const roots = new Set(info.repos.map((repo) => repo.root))
        const kept = Object.fromEntries(
          Object.entries(previous.statuses).filter(([root]) => roots.has(root))
        )
        const repos = info.repos.map((repo) => {
          const old = previous.repos.find((item) => item.root === repo.root)
          return old
            ? {
                ...repo,
                upstream: old.upstream,
                ahead: old.ahead,
                behind: old.behind,
                changeCount: old.changeCount
              }
            : repo
        })
        set({ workspace: info, repos, statuses: kept })
        void get().refreshStatuses()
        return
      }
      set({
        workspace: info,
        repos: info.repos,
        statuses: Object.fromEntries(
          (info.statuses ?? []).map((status) => [status.root, status])
        )
      })
    } catch {
      // Keep the previous repo list on failure.
    }
  },
  refreshStatuses: async (roots) => {
    const generation = workspaceGeneration
    const { repos } = get()
    if (!repos.length) {
      set({ statuses: {} })
      return
    }
    const targets = roots && roots.length ? repos.filter((repo) => roots.includes(repo.root)) : repos
    await Promise.all(
      targets.map(async (repo) => {
        const request = ++statusRequestId
        latestStatusRequest.set(repo.root, request)
        let status: GitStatus | null
        try {
          status = await api.git.status(repo.root)
        } catch {
          status = null
        }
        // 同一仓库已有更新的请求，或期间切换了工作区：这次的结果作废。
        if (generation !== workspaceGeneration || latestStatusRequest.get(repo.root) !== request) return
        latestStatusRequest.delete(repo.root)
        set((state) => {
          const statuses = { ...state.statuses }
          if (status) statuses[repo.root] = status
          else delete statuses[repo.root]
          return {
            statuses,
            repos: state.repos.map((item) =>
              item.root === repo.root && status ? repoWithStatus(item, status) : item
            )
          }
        })
      })
    )
  },
  onFsChanged: (event) => {
    if (event.treeChanged) {
      // 文件清单只在命令面板需要时才重建，这里仅标记过期。
      set((state) => ({ treeVersion: state.treeVersion + 1, fileListLoaded: false }))
    }
    get().scheduleStatusRefresh(event.gitRoots)
  },
  // workspace:changed 与 git:changed 对同一次变化会各来一次，统一在这里合并：
  // 同一窗口内每个仓库只跑一次 git status（大仓库上 --untracked-files=all 很贵）。
  scheduleStatusRefresh: (roots) => {
    if (!roots.length) return
    for (const root of roots) pendingStatusRoots.add(root)
    if (windowHidden() || statusRefreshTimer) return
    statusRefreshTimer = setTimeout(() => get().flushStatusRefresh(), STATUS_REFRESH_DELAY)
  },
  flushStatusRefresh: () => {
    if (statusRefreshTimer) clearTimeout(statusRefreshTimer)
    statusRefreshTimer = null
    if (windowHidden() || !pendingStatusRoots.size) return
    const roots = [...pendingStatusRoots]
    pendingStatusRoots.clear()
    void get().refreshStatuses(roots)
  },
  setIndexStatus: (indexStatus) => set({ indexStatus }),
  clearPendingFile: () => set({ pendingFile: null }),
  reset: () => {
    workspaceGeneration += 1
    latestStatusRequest.clear()
    cancelStatusRefresh()
    set({
      workspace: null,
      fileList: [],
      fileListLoaded: false,
      repos: [],
      statuses: {},
      indexStatus: {
        phase: 'idle',
        filesTotal: 0,
        filesDone: 0,
        symbols: 0,
        truncated: false,
        error: null
      }
    })
  }
}))
