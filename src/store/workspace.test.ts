import { beforeEach, describe, expect, it, vi } from 'vitest'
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
