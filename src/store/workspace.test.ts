import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { GitStatus, RepoInfo, WorkspaceInfo } from '@shared/types'
import { useWorkspaceStore } from './workspace'
import { deferred } from './testing'

const { status, listFiles, refreshRepos } = vi.hoisted(() => ({
  status: vi.fn(),
  listFiles: vi.fn(),
  refreshRepos: vi.fn()
}))

vi.mock('@/lib/api', () => ({
  api: {
    git: { status },
    files: { list: listFiles },
    workspace: { refreshRepos }
  },
  events: {}
}))

function repo(root: string): RepoInfo {
  return {
    root,
    relPath: root,
    name: root,
    branch: 'main',
    detached: false,
    head: `${root}-head`,
    upstream: null,
    ahead: 0,
    behind: 0,
    changeCount: 0
  }
}

function statusOf(root: string, head: string): GitStatus {
  return {
    root,
    branch: 'main',
    detached: false,
    head,
    upstream: null,
    ahead: 0,
    behind: 0,
    files: [],
    staged: [],
    unstaged: [],
    untracked: [],
    conflicted: [],
    clean: true
  }
}

function workspace(...roots: string[]): WorkspaceInfo {
  return {
    path: '/ws',
    name: 'ws',
    repos: roots.map(repo),
    statuses: roots.map((root) => statusOf(root, `${root}-head`))
  }
}

function heads(): Record<string, string | null> {
  return Object.fromEntries(
    Object.entries(useWorkspaceStore.getState().statuses).map(([root, item]) => [
      root,
      item.head
    ])
  )
}

describe('workspace store 乱序响应', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    useWorkspaceStore.getState().reset()
  })

  it('切换工作区后，旧工作区在途的状态刷新不能写回', async () => {
    const slow = deferred<GitStatus>()
    status.mockImplementation((root) => (root === '/old' ? slow.promise : statusOf(root, `${root}-head`)))

    useWorkspaceStore.getState().applyWorkspace(workspace('/old'))
    const pending = useWorkspaceStore.getState().refreshStatuses()
    useWorkspaceStore.getState().applyWorkspace(workspace('/new'))
    slow.resolve(statusOf('/old', 'stale'))
    await pending

    expect(useWorkspaceStore.getState().repos.map((item) => item.root)).toEqual(['/new'])
    expect(heads()).toEqual({ '/new': '/new-head' })
  })

  it('同一仓库的两次刷新乱序返回，只认后发的一次', async () => {
    const first = deferred<GitStatus>()
    const second = deferred<GitStatus>()
    status.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise)
    useWorkspaceStore.getState().applyWorkspace(workspace('/r'))

    const older = useWorkspaceStore.getState().refreshStatuses()
    const newer = useWorkspaceStore.getState().refreshStatuses()
    second.resolve(statusOf('/r', 'newer'))
    await newer
    first.resolve(statusOf('/r', 'older'))
    await older

    expect(heads()).toEqual({ '/r': 'newer' })
    expect(useWorkspaceStore.getState().repos[0].head).toBe('newer')
  })

  it('要刷新的仓库已不在列表里时，保留其它仓库的状态', async () => {
    useWorkspaceStore.getState().applyWorkspace(workspace('/a', '/b'))

    await useWorkspaceStore.getState().refreshStatuses(['/gone'])

    expect(Object.keys(heads()).sort()).toEqual(['/a', '/b'])
  })

  it('切换工作区后，旧工作区的文件清单与仓库列表不能写回', async () => {
    const files = deferred<string[]>()
    const repos = deferred<WorkspaceInfo>()
    listFiles.mockReturnValue(files.promise)
    refreshRepos.mockReturnValue(repos.promise)
    useWorkspaceStore.getState().applyWorkspace(workspace('/old'))

    const pendingFiles = useWorkspaceStore.getState().loadFiles()
    const pendingRepos = useWorkspaceStore.getState().refreshRepos()
    useWorkspaceStore.getState().applyWorkspace(workspace('/new'))
    files.resolve(['old/a.ts'])
    repos.resolve(workspace('/old', '/older'))
    await Promise.all([pendingFiles, pendingRepos])

    expect(useWorkspaceStore.getState().fileList).toEqual([])
    expect(useWorkspaceStore.getState().fileListLoaded).toBe(false)
    expect(useWorkspaceStore.getState().repos.map((item) => item.root)).toEqual(['/new'])
  })
})

describe('workspace store 状态刷新合并', () => {
  const stateOf = () => useWorkspaceStore.getState()
  const fsEvent = (...gitRoots: string[]) => ({ paths: [], gitRoots, treeChanged: false })
  const refreshed = () => status.mock.calls.map((call) => call[0] as string).sort()

  beforeEach(() => {
    vi.clearAllMocks()
    vi.useFakeTimers()
    status.mockImplementation((root: string) => statusOf(root, `${root}-head`))
    stateOf().reset()
  })

  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  it('同一窗口内先后到达的事件累积各自的仓库，不会只刷新最后一个', async () => {
    stateOf().applyWorkspace(workspace('/a', '/b'))
    stateOf().onFsChanged(fsEvent('/a'))
    await vi.advanceTimersByTimeAsync(100)
    stateOf().onFsChanged(fsEvent('/b'))
    await vi.advanceTimersByTimeAsync(400)

    expect(refreshed()).toEqual(['/a', '/b'])
  })

  it('workspace:changed 与 git:changed 对同一仓库只跑一次 status', async () => {
    stateOf().applyWorkspace(workspace('/a'))
    stateOf().onFsChanged(fsEvent('/a'))
    stateOf().scheduleStatusRefresh(['/a'])
    stateOf().onFsChanged(fsEvent('/a'))
    await vi.advanceTimersByTimeAsync(500)

    expect(refreshed()).toEqual(['/a'])

    stateOf().scheduleStatusRefresh(['/a'])
    await vi.advanceTimersByTimeAsync(500)
    expect(refreshed()).toEqual(['/a', '/a'])
  })

  it('窗口不可见时不刷新，重新可见后统一补一次', async () => {
    stateOf().applyWorkspace(workspace('/a', '/b'))
    vi.stubGlobal('document', { visibilityState: 'hidden' })
    stateOf().onFsChanged(fsEvent('/a'))
    stateOf().scheduleStatusRefresh(['/b'])
    stateOf().onFsChanged(fsEvent('/a'))
    await vi.advanceTimersByTimeAsync(2000)
    expect(status).not.toHaveBeenCalled()

    stateOf().flushStatusRefresh()
    expect(status).not.toHaveBeenCalled()

    vi.stubGlobal('document', { visibilityState: 'visible' })
    stateOf().flushStatusRefresh()
    await vi.advanceTimersByTimeAsync(0)
    expect(refreshed()).toEqual(['/a', '/b'])

    stateOf().flushStatusRefresh()
    expect(refreshed()).toEqual(['/a', '/b'])
  })

  it('刷新计时器触发时窗口已隐藏，待刷新的仓库留到重新可见', async () => {
    stateOf().applyWorkspace(workspace('/a'))
    stateOf().onFsChanged(fsEvent('/a'))
    vi.stubGlobal('document', { visibilityState: 'hidden' })
    await vi.advanceTimersByTimeAsync(500)
    expect(status).not.toHaveBeenCalled()

    vi.stubGlobal('document', { visibilityState: 'visible' })
    stateOf().flushStatusRefresh()
    await vi.advanceTimersByTimeAsync(0)
    expect(refreshed()).toEqual(['/a'])
  })

  it('切换工作区后，旧工作区待处理的刷新作废', async () => {
    stateOf().applyWorkspace(workspace('/old'))
    stateOf().onFsChanged(fsEvent('/old'))
    stateOf().applyWorkspace(workspace('/new'))
    await vi.advanceTimersByTimeAsync(500)
    expect(status).not.toHaveBeenCalled()

    vi.stubGlobal('document', { visibilityState: 'hidden' })
    stateOf().scheduleStatusRefresh(['/new'])
    stateOf().reset()
    vi.stubGlobal('document', { visibilityState: 'visible' })
    stateOf().applyWorkspace(workspace('/new'))
    stateOf().flushStatusRefresh()
    await vi.advanceTimersByTimeAsync(500)
    expect(status).not.toHaveBeenCalled()
  })

  it('后端只返回轻量仓库信息时，打开工作区后异步补读状态', async () => {
    stateOf().applyWorkspace({ ...workspace('/a', '/b'), statuses: [] })
    expect(stateOf().statuses).toEqual({})
    await vi.advanceTimersByTimeAsync(0)

    expect(refreshed()).toEqual(['/a', '/b'])
    expect(Object.keys(stateOf().statuses).sort()).toEqual(['/a', '/b'])
  })

  it('没有仓库或已带状态时不额外读取', async () => {
    stateOf().applyWorkspace({ ...workspace(), statuses: [] })
    stateOf().applyWorkspace(workspace('/a'))
    await vi.advanceTimersByTimeAsync(0)
    expect(status).not.toHaveBeenCalled()
  })

  it('补读状态期间切换工作区，旧结果不能写回', async () => {
    const slow = deferred<GitStatus>()
    status.mockReturnValueOnce(slow.promise)
    stateOf().applyWorkspace({ ...workspace('/old'), statuses: [] })
    stateOf().applyWorkspace(workspace('/new'))
    slow.resolve(statusOf('/old', 'stale'))
    await vi.advanceTimersByTimeAsync(0)

    expect(heads()).toEqual({ '/new': '/new-head' })
  })

  it('刷新仓库列表只带轻量信息时，沿用已有状态并随后补读', async () => {
    stateOf().applyWorkspace(workspace('/a'))
    const dirty = { ...statusOf('/a', '/a-head'), files: [{ path: 'x.ts' }] } as unknown as GitStatus
    useWorkspaceStore.setState({ statuses: { '/a': dirty } })
    refreshRepos.mockResolvedValue({ ...workspace('/a'), statuses: [] })
    const fresh = deferred<GitStatus>()
    status.mockReturnValueOnce(fresh.promise)

    await stateOf().refreshRepos()
    expect(stateOf().statuses['/a']).toBe(dirty)
    expect(refreshed()).toEqual(['/a'])

    const clean = statusOf('/a', 'new-head')
    fresh.resolve(clean)
    await vi.advanceTimersByTimeAsync(0)
    expect(stateOf().statuses['/a']).toBe(clean)
  })
})
