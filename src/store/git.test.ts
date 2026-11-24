import { beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  GitChangedFile,
  GitCommit,
  GitCommitDetail,
  GitDiff,
  GitLogResult,
  GitScope
} from '@shared/types'
import { useGitStore } from './git'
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
