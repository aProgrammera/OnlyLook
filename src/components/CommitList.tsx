import { useEffect, useMemo, useRef } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { FileText, Search, X } from 'lucide-react'
import { CommitGraph } from './CommitGraph'
import { Spinner } from './Spinner'
import { useGitStore } from '@/store/git'
import { timeAgo } from '@/lib/format'
import { basename } from '@/lib/path'

export function CommitList() {
  const commits = useGitStore((state) => state.commits)
  const graph = useGitStore((state) => state.graph)
  const loading = useGitStore((state) => state.loading)
  const loadingMore = useGitStore((state) => state.loadingMore)
  const hasMore = useGitStore((state) => state.hasMore)
  const error = useGitStore((state) => state.error)
  const selectedHash = useGitStore((state) => state.selectedHash)
  const selectCommit = useGitStore((state) => state.selectCommit)
  const loadMore = useGitStore((state) => state.loadMore)
  const commitSearch = useGitStore((state) => state.commitSearch)
  const setCommitSearch = useGitStore((state) => state.setCommitSearch)
  const searchCommits = useGitStore((state) => state.searchCommits)
  const fileHistoryPath = useGitStore((state) => state.fileHistoryPath)
  const clearFileHistory = useGitStore((state) => state.clearFileHistory)
  const openFileHistoryForCurrent = useGitStore((state) => state.openFileHistoryForCurrent)
  const scope = useGitStore((state) => state.scope)
  const scrollRef = useRef<HTMLDivElement>(null)
  const searchRef = useRef<HTMLInputElement>(null)
  const mounted = useRef(false)
  const initializedSearch = useRef(false)

  const virtualizer = useVirtualizer({
    count: commits.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 46,
    overscan: 14
  })

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])

  useEffect(() => {
    if (!mounted.current) return
    if (!initializedSearch.current) {
      initializedSearch.current = true
      return
    }
    const timer = setTimeout(() => {
      void searchCommits()
    }, 320)
    return () => clearTimeout(timer)
  }, [commitSearch])

  useEffect(() => {
    if (!selectedHash) return
    const index = commits.findIndex((commit) => commit.hash === selectedHash)
    if (index >= 0) virtualizer.scrollToIndex(index, { align: 'auto' })
  }, [selectedHash])

  const maxLanes = graph.maxLanes
  const totalChanges = commits.length
  const historyLabel = useMemo(() => {
    if (fileHistoryPath) return basename(fileHistoryPath)
    if (scope.kind === 'all') return '全部分支'
    return scope.label
  }, [fileHistoryPath, scope])

  return (
    <div className="commit-list">
      <div className="commit-toolbar">
        <div className="commit-search">
          <Search size={12} />
          <input
            ref={searchRef}
            value={commitSearch}
            onChange={(event) => setCommitSearch(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter') {
                event.preventDefault()
                void searchCommits()
              }
              if (event.key === 'Escape') {
                event.stopPropagation()
                if (commitSearch) setCommitSearch('')
              }
            }}
            placeholder="搜索提交信息…"
            spellCheck={false}
          />
          {commitSearch ? (
            <button
              className="commit-search-clear"
              onClick={() => setCommitSearch('')}
              aria-label="清空提交搜索"
            >
              <X size={11} />
            </button>
          ) : null}
        </div>
        <span className="commit-toolbar-count">
          {loading ? '读取中' : `${totalChanges}${hasMore ? '+' : ''} 个提交`}
        </span>
      </div>

      {scope.kind === 'line' ? (
        <div className="commit-scope">
          <FileText size={12} />
          <span className="truncate" title={scope.value ?? ''}>
            第 {scope.line} 行 · {scope.value ? basename(scope.value) : ''}
          </span>
          <button
            className="commit-scope-link"
            title="查看整个文件的历史"
            onClick={() => void openFileHistoryForCurrent()}
          >
            整个文件
          </button>
          <button onClick={() => void clearFileHistory()} aria-label="退出行历史">
            <X size={11} />
          </button>
        </div>
      ) : fileHistoryPath ? (
        <div className="commit-scope">
          <FileText size={12} />
          <span className="truncate" title={fileHistoryPath}>
            文件历史：{historyLabel}
          </span>
          <button onClick={() => void clearFileHistory()} aria-label="退出文件历史">
            <X size={11} />
          </button>
        </div>
      ) : scope.kind !== 'all' ? (
        <div className="commit-scope">
          <span className="dim">{scope.kind === 'tag' ? '标签' : '分支'}</span>
          <span className="truncate">{scope.label}</span>
        </div>
      ) : null}

      {error ? <div className="commit-error">{error}</div> : null}

      <div
        ref={scrollRef}
        className="commit-scroll"
        tabIndex={0}
        onScroll={(event) => {
          const target = event.currentTarget
          if (
            hasMore &&
            !loading &&
            !loadingMore &&
            target.scrollTop + target.clientHeight >= target.scrollHeight - 320
          ) {
            void loadMore()
          }
        }}
        onKeyDown={(event) => {
          if (event.key === '/' && document.activeElement !== searchRef.current) {
            event.preventDefault()
            searchRef.current?.focus()
            return
          }
          if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            event.preventDefault()
            const current = commits.findIndex((commit) => commit.hash === selectedHash)
            const nextIndex =
              event.key === 'ArrowDown'
                ? Math.min(commits.length - 1, current + 1)
                : Math.max(0, current <= 0 ? 0 : current - 1)
            const next = commits[nextIndex]
            if (next) {
              void selectCommit(next.hash)
              virtualizer.scrollToIndex(nextIndex, { align: 'auto' })
            }
          }
        }}
      >
        {loading && !commits.length ? (
          <div className="commit-loading">
            <Spinner size={16} />
            正在读取提交历史…
          </div>
        ) : !commits.length ? (
          <div className="commit-empty">
            {commitSearch ? '没有匹配的提交' : '当前范围没有提交'}
          </div>
        ) : (
          <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
            {virtualizer.getVirtualItems().map((virtualRow) => {
              const commit = commits[virtualRow.index]
              if (!commit) return null
              const row = graph.rows[virtualRow.index]
              const selected = commit.hash === selectedHash
              return (
                <button
                  key={commit.hash}
                  className={`commit-row ${selected ? 'selected' : ''}`}
                  style={{
                    position: 'absolute',
                    top: 0,
                    left: 0,
                    right: 0,
                    height: virtualRow.size,
                    transform: `translateY(${virtualRow.start}px)`
                  }}
                  onClick={() => void selectCommit(commit.hash)}
                >
                  <div className="commit-graph-cell">
                    {row ? (
                      <CommitGraph row={row} maxLanes={maxLanes} selected={selected} />
                    ) : null}
                  </div>
                  <div className="commit-main">
                    <div className="commit-subject-line">
                      <span className="commit-subject">{commit.subject || '（无提交信息）'}</span>
                    </div>
                    <div className="commit-meta">
                      {commit.refs.slice(0, 2).map((ref) => (
                        <span
                          key={`${ref.type}-${ref.name}`}
                          className={`commit-ref ref-${ref.type} ${ref.current ? 'current' : ''}`}
                        >
                          {ref.type === 'tag' ? '⌂ ' : ''}
                          {ref.name}
                        </span>
                      ))}
                      {commit.refs.length > 2 ? (
                        <span className="commit-ref">+{commit.refs.length - 2}</span>
                      ) : null}
                      <span>{commit.author}</span>
                      <span className="commit-dot">·</span>
                      <span>{timeAgo(commit.date)}</span>
                      <span className="commit-dot">·</span>
                      <span className="mono commit-hash">{commit.shortHash}</span>
                    </div>
                  </div>
                </button>
              )
            })}
          </div>
        )}
        {loadingMore ? (
          <div className="commit-loading-more">
            <Spinner size={12} />
            加载更多…
          </div>
        ) : null}
      </div>

      {hasMore && scope.kind !== 'line' ? (
        <button className="commit-load-more" onClick={() => void loadMore()} disabled={loadingMore}>
          加载更多提交
        </button>
      ) : null}
    </div>
  )
}
