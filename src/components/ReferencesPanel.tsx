import { useMemo, useRef } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { ChevronRight, ListTree, X } from 'lucide-react'
import type { SearchMatch } from '@shared/types'
import { FileIcon } from './FileIcon'
import { Resizer } from './Resizer'
import { useUiStore } from '@/store/ui'
import { openFileFromSearch } from '@/lib/actions'
import { basename, dirname } from '@/lib/path'

type Row =
  | { type: 'file'; file: string; count: number }
  | { type: 'match'; match: SearchMatch; index: number }

export function ReferencesPanel() {
  const references = useUiStore((state) => state.references)
  const close = useUiStore((state) => state.closeReferences)
  const setHeight = useUiStore((state) => state.setReferencesHeight)
  const scrollRef = useRef<HTMLDivElement>(null)

  const grouped = references.groups.length > 0
  const total = grouped
    ? references.groups.reduce((sum, group) => sum + group.matches.length, 0)
    : references.matches.length

  const rows = useMemo<Row[]>(() => {
    const groups = new Map<string, SearchMatch[]>()
    for (const match of references.matches) {
      const list = groups.get(match.file) ?? []
      list.push(match)
      groups.set(match.file, list)
    }
    const next: Row[] = []
    for (const [file, matches] of groups) {
      next.push({ type: 'file', file, count: matches.length })
      matches.forEach((match, index) => next.push({ type: 'match', match, index }))
    }
    return next
  }, [references.matches])

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (index) => (rows[index]?.type === 'file' ? 26 : 24),
    overscan: 16
  })

  if (!references.open) return null

  return (
    <div className="references-panel" style={{ height: references.height }}>
      <Resizer
        orientation="horizontal"
        onDrag={(delta) => setHeight(references.height - delta)}
      />
      <div className="references-head">
        <div className="references-title">
          <ListTree size={13} />
          <span>
            {grouped ? '层级' : '引用'} <span className="mono references-word">{references.word}</span>
          </span>
          <span className="references-count">{total}</span>
          {references.truncated ? <span className="dim">已截断</span> : null}
        </div>
        <button className="icon-button small" onClick={close} aria-label="关闭引用面板">
          <X size={13} />
        </button>
      </div>
      <div ref={scrollRef} className="references-list">
        {grouped ? (
          references.groups.map((group) => (
            <div key={group.heading}>
              <div className="references-heading">{group.heading}</div>
              {group.matches.map((match) => (
                <button
                  key={`${group.heading}-${match.file}-${match.line}-${match.column}`}
                  className="references-row"
                  onClick={() => openFileFromSearch(match.file, match.line, match.column, match.endColumn)}
                >
                  <span className="references-line">{match.line}</span>
                  <span className="references-text mono">{match.text}</span>
                </button>
              ))}
            </div>
          ))
        ) : !references.matches.length ? (
          <div className="references-empty">没有找到引用</div>
        ) : (
          <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
            {virtualizer.getVirtualItems().map((virtualRow) => {
              const row = rows[virtualRow.index]
              if (!row) return null
              if (row.type === 'file') {
                return (
                  <div
                    key={`file-${row.file}`}
                    className="references-file"
                    style={{
                      position: 'absolute',
                      top: 0,
                      left: 0,
                      right: 0,
                      height: virtualRow.size,
                      transform: `translateY(${virtualRow.start}px)`
                    }}
                  >
                    <ChevronRight size={10} className="rotated" />
                    <FileIcon name={row.file} size={12} />
                    <span>{basename(row.file)}</span>
                    <span className="dim">{dirname(row.file)}</span>
                    <span className="references-file-count">{row.count}</span>
                  </div>
                )
              }
              const offset = row.match.textOffset ?? 0
              const start = Math.max(0, row.match.column - 1 - offset)
              const end = Math.max(start, row.match.endColumn - 1 - offset)
              return (
                <button
                  key={`ref-${row.match.file}-${row.match.line}-${row.match.column}-${row.index}`}
                  className="references-row"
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
                  <span className="references-line">{row.match.line}</span>
                  <span className="references-text mono">
                    {offset > 0 ? '…' : null}
                    {row.match.text.slice(0, start)}
                    <mark>{row.match.text.slice(start, end) || row.match.matchText}</mark>
                    {row.match.text.slice(end)}
                  </span>
                </button>
              )
            })}
          </div>
        )}
      </div>
    </div>
  )
}
