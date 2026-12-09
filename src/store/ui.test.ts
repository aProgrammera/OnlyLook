import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { SearchResult } from '@shared/types'
import { useUiStore } from './ui'
import { deferred } from './testing'

const { search, cancelSearch } = vi.hoisted(() => ({
  search: vi.fn(),
  cancelSearch: vi.fn(async () => undefined)
}))

vi.mock('@/lib/api', () => ({ api: { files: { search, cancelSearch } }, events: {} }))

function result(file: string): SearchResult {
  return {
    matches: [{ file, line: 1, column: 1, endColumn: 2, text: 'x', textOffset: 0, matchText: 'x' }],
    fileCount: 1,
    truncated: false,
    elapsedMs: 1,
    error: null
  }
}

describe('ui store 搜索', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    useUiStore.getState().clearSearch()
  })

  it('搜索进行中清空输入框，旧结果晚到不能重新冒出来，并取消后端搜索', async () => {
    const pending = deferred<SearchResult>()
    search.mockReturnValueOnce(pending.promise)
    useUiStore.getState().setSearchQuery('foo')
    const running = useUiStore.getState().runSearch()
    const requestId = search.mock.calls[0][0] as number

    useUiStore.getState().setSearchQuery('')
    await useUiStore.getState().runSearch()
    expect(cancelSearch).toHaveBeenCalledWith(requestId)
    expect(useUiStore.getState().search.loading).toBe(false)

    pending.resolve(result('stale.ts'))
    await running
    expect(useUiStore.getState().search.results).toBeNull()
    expect(useUiStore.getState().search.loading).toBe(false)
  })

  it('清空后重新输入，新请求的结果正常显示', async () => {
    const slow = deferred<SearchResult>()
    search.mockReturnValueOnce(slow.promise).mockResolvedValueOnce(result('fresh.ts'))
    useUiStore.getState().setSearchQuery('foo')
    const stale = useUiStore.getState().runSearch()
    useUiStore.getState().setSearchQuery('  ')
    await useUiStore.getState().runSearch()
    useUiStore.getState().setSearchQuery('bar')
    await useUiStore.getState().runSearch()
    slow.resolve(result('stale.ts'))
    await stale

    expect(useUiStore.getState().search.results?.matches[0].file).toBe('fresh.ts')
  })

  it('空查询不会发起搜索请求', async () => {
    useUiStore.getState().setSearchQuery('')
    await useUiStore.getState().runSearch()
    expect(search).not.toHaveBeenCalled()
  })
})

describe('ui store 专注模式', () => {
  it('切换专注模式并恢复到常规布局', () => {
    useUiStore.getState().setZenMode(false)
    useUiStore.getState().toggleZenMode()
    expect(useUiStore.getState().zenMode).toBe(true)
    useUiStore.getState().toggleZenMode()
    expect(useUiStore.getState().zenMode).toBe(false)
    useUiStore.getState().setZenMode(true)
    expect(useUiStore.getState().zenMode).toBe(true)
    useUiStore.getState().setZenMode(true)
    expect(useUiStore.getState().zenMode).toBe(true)
    useUiStore.getState().setZenMode(false)
  })
})
