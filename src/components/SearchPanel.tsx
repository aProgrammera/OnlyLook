import { useEffect, useMemo, useRef } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import {
  CaseSensitive,
  ChevronRight,
  Filter,
  Regex,
  Search,
  WholeWord,
  X
} from 'lucide-react'
import type { SearchMatch } from '@shared/types'
import { FileIcon } from './FileIcon'
import { Spinner } from './Spinner'
import { useUiStore } from '@/store/ui'
import { openFileFromSearch } from '@/lib/actions'
import { basename, dirname } from '@/lib/path'

type Row =
  | { type: 'file'; file: string; count: number }
  | { type: 'match'; file: string; match: SearchMatch; index: number }

function HighlightedLine({ match }: { match: SearchMatch }) {
  // text 可能只是整行的片段（超长行），列号需要按片段起点回移。
  const offset = match.textOffset ?? 0
  const start = Math.max(0, match.column - 1 - offset)
  const end = Math.max(start, match.endColumn - 1 - offset)
  const before = match.text.slice(0, start)
  const hit = match.text.slice(start, end)
  const after = match.text.slice(end)
  return (
    <span className="search-line-text mono">
      {offset > 0 ? '…' : null}
      {before}
      <mark>{hit || match.matchText}</mark>
      {after}
    </span>
  )
}

export function SearchPanel() {
  const search = useUiStore((state) => state.search)
  const focusNonce = useUiStore((state) => state.searchFocusNonce)
  const setQuery = useUiStore((state) => state.setSearchQuery)
  const setOption = useUiStore((state) => state.setSearchOption)
  const setGlob = useUiStore((state) => state.setSearchGlob)
  const toggleFilters = useUiStore((state) => state.toggleSearchFilters)
  const runSearch = useUiStore((state) => state.runSearch)
  const clearSearch = useUiStore((state) => state.clearSearch)
  const closeSearch = useUiStore((state) => state.closeSearch)
  const toggleGroup = useUiStore((state) => state.toggleGroup)
  const inputRef = useRef<HTMLInputElement>(null)
  const scrollRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    inputRef.current?.focus()
    inputRef.current?.select()
  }, [focusNonce])

  useEffect(() => {
    const timer = setTimeout(() => {
      void runSearch()
    }, 240)
    return () => clearTimeout(timer)
  }, [search.query, search.caseSensitive, search.wholeWord, search.regex, search.include, search.exclude, runSearch])

  const rows = useMemo<Row[]>(() => {
    const result = search.results
    if (!result) return []
    const groups = new Map<string, SearchMatch[]>()
    for (const match of result.matches) {
      const list = groups.get(match.file) ?? []
      list.push(match)
      groups.set(match.file, list)
    }
    const next: Row[] = []
    for (const [file, matches] of groups) {
      next.push({ type: 'file', file, count: matches.length })
      if (!search.collapsed[file]) {
        matches.forEach((match, index) => next.push({ type: 'match', file, match, index }))
      }
    }
    return next
  }, [search.results, search.collapsed])

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (index) => (rows[index]?.type === 'file' ? 27 : 24),
    overscan: 24
  })

  useEffect(() => {
    if (scrollRef.current) scrollRef.current.scrollTop = 0
  }, [search.results?.matches])

  const result = search.results

  return (
    <div className="search-panel">
      <div className="search-input-wrap">
        <Search size={13} className="search-input-icon" />
        <input
          ref={inputRef}
          value={search.query}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter') void runSearch()
            if (event.key === 'Escape') {
              event.stopPropagation()
              if (search.query) clearSearch()
              else closeSearch()
            }
          }}
          placeholder="搜索文件夹中的文本"
          spellCheck={false}
          aria-label="在文件夹中搜索"
        />
        {search.loading ? <Spinner size={13} /> : null}
        {search.query ? (
          <button className="search-clear" onClick={clearSearch} aria-label="清空搜索">
            <X size={12} />
          </button>
        ) : null}
      </div>

      <div className="search-options">
        <div className="search-toggles">
          <button
            className={`search-toggle ${search.caseSensitive ? 'active' : ''}`}
            onClick={() => setOption('caseSensitive', !search.caseSensitive)}
            title="区分大小写"
            aria-pressed={search.caseSensitive}
          >
            <CaseSensitive size={14} />
          </button>
          <button
            className={`search-toggle ${search.wholeWord ? 'active' : ''}`}
            onClick={() => setOption('wholeWord', !search.wholeWord)}
            title="全字匹配"
            aria-pressed={search.wholeWord}
          >
            <WholeWord size={14} />
          </button>
          <button
            className={`search-toggle ${search.regex ? 'active' : ''}`}
            onClick={() => setOption('regex', !search.regex)}
            title="正则表达式"
            aria-pressed={search.regex}
          >
            <Regex size={14} />
          </button>
        </div>
        <button
          className={`search-filter-button ${search.showFilters ? 'active' : ''}`}
          onClick={toggleFilters}
          title="包含 / 排除"
          aria-pressed={search.showFilters}
        >
          <Filter size={13} />
        </button>
      </div>

      {search.showFilters ? (
        <div className="search-filters">
          <input
            value={search.include}
            onChange={(event) => setGlob('include', event.target.value)}
            placeholder="包含：*.java, src/**"
            spellCheck={false}
          />
          <input
            value={search.exclude}
            onChange={(event) => setGlob('exclude', event.target.value)}
            placeholder="排除：**/target/**"
            spellCheck={false}
          />
        </div>
      ) : null}

      {search.error ? <div className="search-error">{search.error}</div> : null}

      {result ? (
        <div className="search-summary">
          <span>
            {result.fileCount} 个文件 · {result.matches.length} 处
          </span>
          <span className="dim">{result.elapsedMs} ms</span>
        </div>
      ) : null}

      <div ref={scrollRef} className="search-results">
        {!search.query ? (
          <div className="search-placeholder">
            <Search size={22} strokeWidth={1.4} />
            <p>搜索整个文件夹</p>
            <span>支持全字、大小写与正则；结果会按文件分组。</span>
          </div>
        ) : !search.loading && result && !result.matches.length && !search.error ? (
          <div className="search-placeholder">
            <p>没有找到「{search.query}」</p>
            <span>试试更短的关键词，或调整包含/排除范围。</span>
          </div>
        ) : (
          <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
            {virtualizer.getVirtualItems().map((virtualRow) => {
              const row = rows[virtualRow.index]
              if (!row) return null
              if (row.type === 'file') {
                const collapsed = Boolean(search.collapsed[row.file])
                return (
                  <button
                    key={`file-${row.file}`}
                    className="search-file-row"
                    style={{
                      position: 'absolute',
                      top: 0,
                      left: 0,
                      right: 0,
                      height: virtualRow.size,
                      transform: `translateY(${virtualRow.start}px)`
                    }}
                    onClick={() => toggleGroup(row.file)}
                  >
                    <ChevronRight size={11} className={collapsed ? '' : 'rotated'} />
                    <FileIcon name={row.file} size={12} />
                    <span className="search-file-name">{basename(row.file)}</span>
                    <span className="search-file-dir">{dirname(row.file)}</span>
                    <span className="search-file-count">{row.count}</span>
                  </button>
                )
              }
              return (
                <button
                  key={`match-${row.file}-${row.match.line}-${row.match.column}-${row.index}`}
                  className="search-match-row"
                  style={{
                    position: 'absolute',
                    top: 0,
                    left: 0,
                    right: 0,
                    height: virtualRow.size,
                    transform: `translateY(${virtualRow.start}px)`
                  }}
                  onClick={() =>
                    openFileFromSearch(
                      row.match.file,
                      row.match.line,
                      row.match.column,
                      row.match.endColumn
                    )
                  }
                >
                  <span className="search-line-no">{row.match.line}</span>
                  <HighlightedLine match={row.match} />
                </button>
              )
            })}
          </div>
        )}
      </div>

      {result?.truncated ? (
        <div className="search-truncated">结果过多，只显示前 {result.matches.length} 处</div>
      ) : null}
    </div>
  )
}
