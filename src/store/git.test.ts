import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  GitChangedFile,
  GitCommit,
  GitCommitDetail,
  GitDiff,
  GitLogResult,
  GitScope,
  GitStatusFile
} from '@shared/types'
import { markGitStale, takeGitStale, useGitStore } from './git'
import { deferred } from './testing'

const { git } = vi.hoisted(() => ({
  git: {
    log: vi.fn(),
    commit: vi.fn(),
    commitDiff: vi.fn(),
    workingDiff: vi.fn(),
    branches: vi.fn(async () => []),
    tags: vi.fn(async () => [])
  }
}))

vi.mock('@/lib/api', () => ({ api: { git }, events: {} }))

const ROOT = '/repo'

function commit(hash: string): GitCommit {
  return {
    hash,
    shortHash: hash.slice(0, 7),
    parents: [],
    author: 'Ada',
    authorEmail: 'ada@example.com',
    date: '2026-11-17T10:00:00+08:00',
    subject: hash,
    refs: []
  }
}

function page(...hashes: string[]): GitLogResult {
  return { commits: hashes.map(commit), hasMore: false }
}

function branch(value: string): GitScope {
  return { kind: 'branch', value, label: value }
}

function file(path: string): GitChangedFile {
  return { path, status: 'M', additions: 0, deletions: 0, binary: false }
}

function detail(hash: string): GitCommitDetail {
  return {
    ...commit(hash),
    body: '',
    committer: 'Ada',
    committerEmail: 'ada@example.com',
    committerDate: '',
    files: [],
    insertions: 0,
    deletions: 0,
    isMerge: false,
    isRoot: false
  }
}

function hashes(): string[] {
  return useGitStore.getState().commits.map((item) => item.hash)
}

describe('git store 乱序响应', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    useGitStore.getState().resetForWorkspace()
    useGitStore.setState({
      loading: false,
      loadingMore: false,
      detailLoading: false,
      diffLoading: false,
      detail: null,
      diff: null,
      logRoot: null
    })
  })

  it('切换范围后，旧范围的日志晚到不能覆盖新范围', async () => {
    const slow = deferred<GitLogResult>()
    const fast = deferred<GitLogResult>()
    git.log.mockReturnValueOnce(slow.promise).mockReturnValueOnce(fast.promise)
    useGitStore.setState({ repoRoot: ROOT, scope: branch('main') })

    const stale = useGitStore.getState().loadLog(true)
    useGitStore.setState({ scope: branch('dev') })
    const latest = useGitStore.getState().loadLog(true)
    fast.resolve(page('dev'))
    await latest
    expect(hashes()).toEqual(['dev'])

    slow.resolve(page('main'))
    await stale
    expect(hashes()).toEqual(['dev'])
  })

  it('翻页请求返回前重新加载，旧页不能追加进新列表', async () => {
    const stalePage = deferred<GitLogResult>()
    const fresh = deferred<GitLogResult>()
    git.log.mockReturnValueOnce(stalePage.promise).mockReturnValueOnce(fresh.promise)
    useGitStore.setState({
      repoRoot: ROOT,
      scope: branch('main'),
      commits: [commit('a')],
      hasMore: true
    })

    const more = useGitStore.getState().loadMore()
    const reset = useGitStore.getState().loadLog(true)
    fresh.resolve(page('x'))
    await reset
    stalePage.resolve(page('a', 'b'))
    await more

    expect(hashes()).toEqual(['x'])
  })

  it('过期请求失败不报错，也不打断新请求的加载状态', async () => {
    const stale = deferred<GitLogResult>()
    const latest = deferred<GitLogResult>()
    git.log.mockReturnValueOnce(stale.promise).mockReturnValueOnce(latest.promise)
    useGitStore.setState({ repoRoot: ROOT, scope: branch('main') })

    const first = useGitStore.getState().loadLog(true)
    useGitStore.setState({ scope: branch('dev') })
    const second = useGitStore.getState().loadLog(true)
    stale.reject(new Error('旧请求失败'))
    await first
    expect(useGitStore.getState().error).toBeNull()
    expect(useGitStore.getState().loading).toBe(true)

    latest.resolve(page('dev'))
    await second
    expect(useGitStore.getState().loading).toBe(false)
  })

  it('同一提交下切换文件，旧文件的 diff 晚到不能盖住当前文件', async () => {
    const slow = deferred<GitDiff>()
    const fast = deferred<GitDiff>()
    git.commitDiff.mockImplementation((_root, _hash, path) =>
      path === 'a.ts' ? slow.promise : fast.promise
    )
    useGitStore.setState({ repoRoot: ROOT, selectedHash: 'h1' })

    const stale = useGitStore.getState().selectCommitFile(file('a.ts'))
    const latest = useGitStore.getState().selectCommitFile(file('b.ts'))
    fast.resolve({ path: 'b.ts' } as GitDiff)
    await latest
    slow.resolve({ path: 'a.ts' } as GitDiff)
    await stale

    expect(useGitStore.getState().selectedCommitFile?.path).toBe('b.ts')
    expect(useGitStore.getState().diff?.path).toBe('b.ts')
  })

  it('同一文件同时有暂存和未暂存改动时，旧请求不能盖住当前选择', async () => {
    const slow = deferred<GitDiff>()
    const fast = deferred<GitDiff>()
    git.workingDiff.mockImplementation((_root, _path, staged) =>
      staged ? slow.promise : fast.promise
    )
    useGitStore.setState({ repoRoot: ROOT })
    const staged: GitStatusFile = {
      path: 'a.ts',
      indexStatus: 'M',
      workStatus: '',
      status: 'M',
      kind: 'staged'
    }
    const unstaged: GitStatusFile = {
      path: 'a.ts',
      indexStatus: '',
      workStatus: 'M',
      status: 'M',
      kind: 'unstaged'
    }

    const stale = useGitStore.getState().selectWorkingFile(staged)
    const latest = useGitStore.getState().selectWorkingFile(unstaged)
    fast.resolve({ path: 'a.ts', mode: 'working' } as GitDiff)
    await latest
    slow.resolve({ path: 'a.ts', mode: 'staged' } as GitDiff)
    await stale

    expect(useGitStore.getState().selectedWorkingFile?.kind).toBe('unstaged')
    expect(useGitStore.getState().diff?.mode).toBe('working')
  })

  it('切换提交后，旧提交详情加载失败不报错', async () => {
    const stale = deferred<GitCommitDetail>()
    git.commit.mockImplementation((_root, hash) =>
      hash === 'h1' ? stale.promise : Promise.resolve(detail('h2'))
    )
    useGitStore.setState({ repoRoot: ROOT })

    const first = useGitStore.getState().selectCommit('h1')
    const second = useGitStore.getState().selectCommit('h2')
    await second
    stale.reject(new Error('旧提交失败'))
    await first

    expect(useGitStore.getState().error).toBeNull()
    expect(useGitStore.getState().selectedHash).toBe('h2')
  })

  it('结果回来前范围已切换但新请求尚未发出，加载状态要收尾', async () => {
    const pending = deferred<GitLogResult>()
    git.log.mockReturnValueOnce(pending.promise)
    useGitStore.setState({ repoRoot: ROOT, scope: branch('main') })

    const loading = useGitStore.getState().loadLog(true)
    useGitStore.setState({ scope: branch('dev'), commits: [] })
    pending.resolve(page('main'))
    await loading

    expect(hashes()).toEqual([])
    expect(useGitStore.getState().loading).toBe(false)
  })

  it('只是改了搜索框文字还没提交，在途请求的结果照常显示', async () => {
    const pending = deferred<GitLogResult>()
    git.log.mockReturnValueOnce(pending.promise)
    useGitStore.setState({ repoRoot: ROOT, scope: branch('main') })

    const loading = useGitStore.getState().loadLog(true)
    useGitStore.getState().setCommitSearch('fix')
    pending.resolve(page('main'))
    await loading

    expect(hashes()).toEqual(['main'])
    expect(useGitStore.getState().loading).toBe(false)
  })
})

describe('git store 静默刷新工作区 diff', () => {
  const unstaged: GitStatusFile = {
    path: 'a.ts',
    indexStatus: '',
    workStatus: 'M',
    status: 'M',
    kind: 'unstaged'
  }
  const diffOf = (tag: string) => ({ path: 'a.ts', mode: 'working', newContent: tag }) as unknown as GitDiff

  beforeEach(() => {
    vi.clearAllMocks()
    useGitStore.getState().resetForWorkspace()
    useGitStore.setState({ repoRoot: ROOT, diff: null, diffLoading: false, selectedWorkingFile: null })
  })

  it('重新选中当前文件时保留旧 diff、不转圈，请求回来再替换', async () => {
    const refresh = deferred<GitDiff>()
    git.workingDiff.mockResolvedValueOnce(diffOf('v1')).mockReturnValueOnce(refresh.promise)

    await useGitStore.getState().selectWorkingFile(unstaged)
    expect(useGitStore.getState().diff).toEqual(diffOf('v1'))

    const pending = useGitStore.getState().selectWorkingFile({ ...unstaged })
    expect(useGitStore.getState().diff).toEqual(diffOf('v1'))
    expect(useGitStore.getState().diffLoading).toBe(false)

    refresh.resolve(diffOf('v2'))
    await pending
    expect(useGitStore.getState().diff).toEqual(diffOf('v2'))
    expect(useGitStore.getState().diffLoading).toBe(false)
  })

  it('选择另一个文件或另一组（暂存/未暂存）时照旧清空并显示加载中', async () => {
    const next = deferred<GitDiff>()
    git.workingDiff.mockResolvedValueOnce(diffOf('v1')).mockReturnValueOnce(next.promise)
    await useGitStore.getState().selectWorkingFile(unstaged)

    const pending = useGitStore.getState().selectWorkingFile({ ...unstaged, kind: 'staged' })
    expect(useGitStore.getState().diff).toBeNull()
    expect(useGitStore.getState().diffLoading).toBe(true)
    next.resolve(diffOf('staged'))
    await pending
  })

  it('还没有 diff（首次加载中）时再次选中，不算静默刷新', async () => {
    const first = deferred<GitDiff>()
    const second = deferred<GitDiff>()
    git.workingDiff.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise)

    const a = useGitStore.getState().selectWorkingFile(unstaged)
    const b = useGitStore.getState().selectWorkingFile({ ...unstaged })
    expect(useGitStore.getState().diffLoading).toBe(true)
    second.resolve(diffOf('latest'))
    await b
    first.resolve(diffOf('old'))
    await a

    expect(useGitStore.getState().diff).toEqual(diffOf('latest'))
  })

  it('静默请求被更新的请求取代后，旧结果晚到不能覆盖', async () => {
    const slow = deferred<GitDiff>()
    const fast = deferred<GitDiff>()
    git.workingDiff
      .mockResolvedValueOnce(diffOf('v1'))
      .mockReturnValueOnce(slow.promise)
      .mockReturnValueOnce(fast.promise)
    await useGitStore.getState().selectWorkingFile(unstaged)

    const stale = useGitStore.getState().selectWorkingFile({ ...unstaged })
    const latest = useGitStore.getState().selectWorkingFile({ ...unstaged })
    fast.resolve(diffOf('v3'))
    await latest
    slow.resolve(diffOf('v2'))
    await stale

    expect(useGitStore.getState().diff).toEqual(diffOf('v3'))
  })

  it('静默刷新失败时继续显示旧 diff，不报错', async () => {
    git.workingDiff.mockResolvedValueOnce(diffOf('v1')).mockRejectedValueOnce(new Error('文件已不存在'))
    await useGitStore.getState().selectWorkingFile(unstaged)
    await useGitStore.getState().selectWorkingFile({ ...unstaged })

    expect(useGitStore.getState().diff).toEqual(diffOf('v1'))
    expect(useGitStore.getState().error).toBeNull()
    expect(useGitStore.getState().diffLoading).toBe(false)
  })
})

describe('git store refreshLight 防抖', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    vi.useFakeTimers()
    useGitStore.getState().resetForWorkspace()
    useGitStore.setState({ repoRoot: ROOT, gitTab: 'history', scope: branch('main') })
    git.log.mockResolvedValue(page('a'))
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('短时间内的多次调用只重载一次分支、标签和提交列表', async () => {
    const calls = [
      useGitStore.getState().refreshLight(),
      useGitStore.getState().refreshLight(),
      useGitStore.getState().refreshLight()
    ]
    await vi.advanceTimersByTimeAsync(100)
    expect(git.branches).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(400)
    await Promise.all(calls)

    expect(git.branches).toHaveBeenCalledTimes(1)
    expect(git.log).toHaveBeenCalledTimes(1)
  })

  it('重载开始后到达的新变化会再触发一次', async () => {
    const first = useGitStore.getState().refreshLight()
    await vi.advanceTimersByTimeAsync(400)
    await first
    const second = useGitStore.getState().refreshLight()
    await vi.advanceTimersByTimeAsync(400)
    await second

    expect(git.branches).toHaveBeenCalledTimes(2)
  })

  it('在变更页只刷新分支和标签，不重载提交列表', async () => {
    useGitStore.setState({ gitTab: 'changes' })
    const pending = useGitStore.getState().refreshLight()
    await vi.advanceTimersByTimeAsync(400)
    await pending

    expect(git.branches).toHaveBeenCalledTimes(1)
    expect(git.log).not.toHaveBeenCalled()
  })

  it('代码视图里记下的过期标记只消费一次，切换工作区后清掉', () => {
    expect(takeGitStale()).toBe(false)
    markGitStale()
    expect(takeGitStale()).toBe(true)
    expect(takeGitStale()).toBe(false)
    markGitStale()
    useGitStore.getState().resetForWorkspace()
    expect(takeGitStale()).toBe(false)
  })
})
