import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type Ref
} from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { Loader2, Pencil, Play, Plus, Square } from 'lucide-react'
import type { DbConnection, DbForeignKey, DbTable } from '@shared/types'
import { api } from '@/lib/api'
import { loadJson, saveJson } from '@/lib/persist'
import { emptyDraft, useDbStore, type DbDraft } from '@/store/db'
import { Resizer } from './Resizer'

const SIDE_KEY = 'glance:db:sideWidth'
const SQL_KEY = 'glance:db:sqlHeight'

function clampSql(value: number, paneHeight: number): number {
  const max = Math.max(72, paneHeight - 96)
  if (!Number.isFinite(value)) return Math.min(240, max)
  return Math.min(max, Math.max(48, Math.round(value)))
}

function clampSide(value: number): number {
  if (!Number.isFinite(value)) return 248
  return Math.min(420, Math.max(180, Math.round(value)))
}

function cellText(value: unknown): string {
  if (value == null) return ''
  if (typeof value === 'object') return JSON.stringify(value)
  return String(value)
}

function draftFrom(conn: DbConnection): DbDraft {
  return {
    id: conn.id,
    name: conn.name,
    kind: conn.kind,
    host: conn.host,
    port: conn.port,
    user: conn.user,
    database: conn.database
  }
}

const SqlEditor = forwardRef(function SqlEditor(
  {
    height,
    running,
    onRun,
    onCancel
  }: {
    height: number
    running: boolean
    onRun: (sql: string) => void
    onCancel: () => void
  },
  ref: Ref<{ insert: (name: string) => void }>
) {
  const sql = useDbStore((state) => state.sql)
  const setSql = useDbStore((state) => state.setSql)
  const inputRef = useRef<HTMLTextAreaElement>(null)
  const caretRef = useRef({ start: 0, end: 0 })

  const rememberCaret = () => {
    const el = inputRef.current
    if (!el) return
    caretRef.current = { start: el.selectionStart ?? 0, end: el.selectionEnd ?? 0 }
  }

  const sqlToRun = () => {
    const current = useDbStore.getState().sql
    const el = inputRef.current
    const start = el?.selectionStart ?? caretRef.current.start
    const end = el?.selectionEnd ?? caretRef.current.end
    if (start !== end) {
      const piece = current.slice(Math.min(start, end), Math.max(start, end)).trim()
      if (piece) return piece
    }
    return current
  }

  useImperativeHandle(ref, () => ({
    insert(name: string) {
      const el = inputRef.current
      const current = useDbStore.getState().sql
      const active = el != null && document.activeElement === el
      const start = active ? (el.selectionStart ?? 0) : caretRef.current.start
      const end = active ? (el.selectionEnd ?? start) : caretRef.current.end
      const before = current.slice(0, start)
      const prefix = /[\w$#]$/.test(before) ? ', ' : ''
      const next = before + prefix + name + current.slice(end)
      const caret = before.length + prefix.length + name.length
      setSql(next)
      caretRef.current = { start: caret, end: caret }
      requestAnimationFrame(() => {
        const node = inputRef.current
        if (!node) return
        node.focus()
        node.setSelectionRange(caret, caret)
      })
    }
  }))

  return (
    <div className="db-sql" style={{ height }}>
      <textarea
        ref={inputRef}
        value={sql}
        spellCheck={false}
        placeholder="SELECT"
        onChange={(event) => setSql(event.target.value)}
        onSelect={rememberCaret}
        onBlur={rememberCaret}
        onKeyUp={rememberCaret}
        onKeyDown={(event) => {
          if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
            event.preventDefault()
            onRun(sqlToRun())
          } else if (event.key === 'Escape' && running) {
            event.preventDefault()
            onCancel()
          }
        }}
      />
      {running ? (
        <button className="icon-button" aria-label="停止" onClick={onCancel}>
          <Square size={13} />
        </button>
      ) : (
        <button
          className="icon-button"
          aria-label="运行"
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => onRun(sqlToRun())}
        >
          <Play size={13} />
        </button>
      )}
    </div>
  )
})

export function DbView() {
  const ready = useDbStore((state) => state.ready)
  const load = useDbStore((state) => state.load)
  const connections = useDbStore((state) => state.connections)
  const activeId = useDbStore((state) => state.activeId)
  const connecting = useDbStore((state) => state.connecting)
  const tables = useDbStore((state) => state.tables)
  const tablesLoading = useDbStore((state) => state.tablesLoading)
  const activeTable = useDbStore((state) => state.activeTable)
  const result = useDbStore((state) => state.result)
  const running = useDbStore((state) => state.running)
  const error = useDbStore((state) => state.error)
  const page = useDbStore((state) => state.page)
  const caption = useDbStore((state) => state.caption)
  const follow = useDbStore((state) => state.follow)
  const connect = useDbStore((state) => state.connect)
  const selectTable = useDbStore((state) => state.selectTable)
  const turnPage = useDbStore((state) => state.turnPage)
  const run = useDbStore((state) => state.run)
  const cancel = useDbStore((state) => state.cancel)
  const save = useDbStore((state) => state.save)
  const remove = useDbStore((state) => state.remove)

  const [side, setSide] = useState(() => clampSide(loadJson(SIDE_KEY, 248)))
  const [sqlHeight, setSqlHeight] = useState(() => loadJson(SQL_KEY, 240))
  const [filter, setFilter] = useState('')
  const [cursor, setCursor] = useState(0)
  const [draft, setDraft] = useState<DbDraft | null>(null)
  const [password, setPassword] = useState('')
  const [saving, setSaving] = useState(false)
  const [foreign, setForeign] = useState<DbForeignKey[]>([])
  const [cell, setCell] = useState<{ title: string; text: string } | null>(null)
  const filterRef = useRef<HTMLInputElement>(null)
  const sqlEditor = useRef<{ insert: (name: string) => void }>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const gridRef = useRef<HTMLDivElement>(null)
  const mainRef = useRef<HTMLDivElement>(null)
  const sqlHeightRef = useRef(sqlHeight)
  sqlHeightRef.current = sqlHeight

  useEffect(() => {
    if (!ready) void load()
  }, [ready, load])

  useEffect(() => {
    if (!activeId || !activeTable) {
      setForeign([])
      return
    }
    let stop = false
    void api.db
      .foreignKeys(activeId, activeTable)
      .then((keys) => {
        if (!stop) setForeign(keys)
      })
      .catch(() => {
        if (!stop) setForeign([])
      })
    return () => {
      stop = true
    }
  }, [activeId, activeTable])

  useEffect(() => {
    if (ready && connections.length === 0 && !draft) setDraft(emptyDraft())
  }, [ready, connections.length, draft])

  useEffect(() => {
    filterRef.current?.focus()
  }, [activeId])

  useEffect(() => {
    gridRef.current?.scrollTo({ top: 0 })
  }, [page, activeTable])

  const filtered = useMemo(() => {
    const term = filter.trim().toLowerCase()
    if (!term) return tables
    return tables.filter((table) => table.name.toLowerCase().includes(term))
  }, [tables, filter])

  useEffect(() => {
    setCursor(0)
  }, [filter, activeId])

  const listVirtual = useVirtualizer({
    count: filtered.length,
    getScrollElement: () => listRef.current,
    estimateSize: () => 24,
    overscan: 16
  })

  const columns = result?.columns ?? []
  const rows = result?.rows ?? []

  const gridVirtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => gridRef.current,
    estimateSize: () => 22,
    overscan: 20
  })

  const template = columns.length ? `repeat(${columns.length}, minmax(128px, 1fr))` : undefined

  const openDraft = (next: DbDraft) => {
    setDraft(next)
    setPassword('')
    setSaving(false)
  }

  const submit = async () => {
    if (!draft || saving) return
    setSaving(true)
    try {
      await save(draft, password || undefined)
      setDraft(null)
      setPassword('')
      setFilter('')
    } catch (saveError) {
      useDbStore.setState({
        error: saveError instanceof Error ? saveError.message : String(saveError)
      })
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="db-view">
      <aside className="db-side" style={{ width: side }}>
        <div className="db-side-bar">
          {connections.length ? (
            <select
              className="db-conn-select"
              value={activeId ?? ''}
              onChange={(event) => void connect(event.target.value)}
              aria-label="连接"
            >
              {connections.map((conn) => (
                <option key={conn.id} value={conn.id}>
                  {conn.name}
                </option>
              ))}
            </select>
          ) : (
            <span className="db-side-title">数据库</span>
          )}
          <button
            className="icon-button small"
            aria-label="新建连接"
            onClick={() => openDraft(emptyDraft())}
          >
            <Plus size={14} />
          </button>
          {activeId ? (
            <button
              className="icon-button small"
              aria-label="编辑连接"
              onClick={() => {
                const conn = connections.find((item) => item.id === activeId)
                if (conn) openDraft(draftFrom(conn))
              }}
            >
              <Pencil size={13} />
            </button>
          ) : null}
        </div>
        <input
          ref={filterRef}
          className="db-filter"
          value={filter}
          placeholder="表"
          spellCheck={false}
          onChange={(event) => setFilter(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === 'ArrowDown') {
              event.preventDefault()
              const next = Math.min(filtered.length - 1, cursor + 1)
              setCursor(next)
              listVirtual.scrollToIndex(next)
            } else if (event.key === 'ArrowUp') {
              event.preventDefault()
              const next = Math.max(0, cursor - 1)
              setCursor(next)
              listVirtual.scrollToIndex(next)
            } else if (event.key === 'Enter') {
              event.preventDefault()
              const table = filtered[cursor]
              if (table) {
                sqlEditor.current?.insert(table.name)
                if (table.name !== activeTable) void selectTable(table)
              }
            }
          }}
        />
        <div className="db-tables" ref={listRef} role="listbox" aria-label="表">
          {tablesLoading || connecting ? (
            <div className="db-quiet">
              <Loader2 size={12} className="spin" />
            </div>
          ) : null}
          <div style={{ height: listVirtual.getTotalSize(), position: 'relative' }}>
            {listVirtual.getVirtualItems().map((item) => {
              const table = filtered[item.index] as DbTable
              const active = table.name === activeTable
              return (
                <button
                  key={table.name}
                  role="option"
                  aria-selected={active}
                  title={table.name}
                  className={`db-table ${active ? 'active' : ''} ${item.index === cursor ? 'cursor' : ''}`}
                  style={{ transform: `translateY(${item.start}px)` }}
                  onMouseDown={(event) => event.preventDefault()}
                  onMouseEnter={() => setCursor(item.index)}
                  onClick={() => {
                    sqlEditor.current?.insert(table.name)
                    if (table.name !== activeTable) void selectTable(table)
                  }}
                >
                  <span>{table.name}</span>
                  {table.kind === 'view' ? <i>view</i> : null}
                </button>
              )
            })}
          </div>
        </div>
      </aside>
      <Resizer
        onDrag={(delta) => {
          const next = clampSide(side + delta)
          setSide(next)
          saveJson(SIDE_KEY, next)
        }}
      />
      <section
        ref={mainRef}
        className="db-main"
        onKeyDown={(event) => {
          const target = event.target as HTMLElement
          if (target.closest('textarea, input, select')) return
          if (event.altKey && event.key === 'ArrowRight') {
            event.preventDefault()
            void turnPage(1)
          } else if (event.altKey && event.key === 'ArrowLeft') {
            event.preventDefault()
            void turnPage(-1)
          }
        }}
      >
        {draft ? (
          <form
            className="db-form"
            onSubmit={(event) => {
              event.preventDefault()
              void submit()
            }}
          >
            <select
              value={draft.kind}
              onChange={(event) => {
                const kind = event.target.value as DbDraft['kind']
                setDraft({
                  ...draft,
                  kind,
                  port: kind === 'oracle' ? 1521 : 3306
                })
              }}
            >
              <option value="mysql">MySQL</option>
              <option value="oracle">Oracle</option>
            </select>
            <input
              value={draft.name}
              placeholder="名称"
              onChange={(event) => setDraft({ ...draft, name: event.target.value })}
            />
            <div className="db-form-row">
              <input
                value={draft.host}
                placeholder="主机"
                onChange={(event) => setDraft({ ...draft, host: event.target.value })}
              />
              <input
                value={String(draft.port)}
                inputMode="numeric"
                onChange={(event) =>
                  setDraft({ ...draft, port: Number(event.target.value) || 0 })
                }
              />
            </div>
            <div className="db-form-row">
              <input
                value={draft.user}
                placeholder="用户"
                onChange={(event) => setDraft({ ...draft, user: event.target.value })}
              />
              <input
                type="password"
                value={password}
                placeholder="密码"
                onChange={(event) => setPassword(event.target.value)}
              />
            </div>
            <input
              value={draft.database}
              placeholder={draft.kind === 'oracle' ? '服务名' : '库'}
              onChange={(event) => setDraft({ ...draft, database: event.target.value })}
            />
            <div className="db-form-actions">
              {draft.id ? (
                <button
                  type="button"
                  className="db-text"
                  onClick={() => {
                    const id = draft.id
                    setDraft(null)
                    if (id) void remove(id)
                  }}
                >
                  删除
                </button>
              ) : (
                <span />
              )}
              <span className="db-form-actions-right">
                <button type="button" className="db-text" onClick={() => setDraft(null)}>
                  取消
                </button>
                <button type="submit" className="primary-button" disabled={saving}>
                  连接
                </button>
              </span>
            </div>
          </form>
        ) : (
          <>
            <SqlEditor
              ref={sqlEditor}
              height={sqlHeight}
              running={running}
              onRun={(text) => void run(text)}
              onCancel={() => void cancel()}
            />
            <div
              className="db-split"
              role="separator"
              aria-orientation="horizontal"
              onPointerDown={(event) => {
                const pane = mainRef.current
                const handle = event.currentTarget
                if (!pane) return
                const startY = event.clientY
                const startH = sqlHeightRef.current
                const maxPane = pane.clientHeight
                handle.setPointerCapture(event.pointerId)
                document.body.classList.add('resizing-row')
                const move = (ev: PointerEvent) => {
                  const next = clampSql(startH + ev.clientY - startY, maxPane)
                  sqlHeightRef.current = next
                  setSqlHeight(next)
                }
                const up = (ev: PointerEvent) => {
                  handle.releasePointerCapture(ev.pointerId)
                  handle.removeEventListener('pointermove', move)
                  handle.removeEventListener('pointerup', up)
                  document.body.classList.remove('resizing-row')
                  saveJson(SQL_KEY, sqlHeightRef.current)
                }
                handle.addEventListener('pointermove', move)
                handle.addEventListener('pointerup', up)
              }}
              onDoubleClick={() => {
                const pane = mainRef.current
                const next = pane ? Math.round(pane.clientHeight * 0.34) : 240
                sqlHeightRef.current = next
                setSqlHeight(next)
                saveJson(SQL_KEY, next)
              }}
            />
            {columns.length ? (
              <div className="db-bar">
                <span className="db-bar-name">{caption || activeTable || '结果'}</span>
                {running ? <Loader2 size={12} className="spin" /> : null}
                {result ? (
                  <span className="db-meta">
                    {result.rows.length}
                    {result.truncated ? '+' : ''} 行 · {result.elapsedMs} ms
                    {!result.ordered && (result.truncated || page > 0) ? ' · 顺序不固定' : ''}
                  </span>
                ) : null}
                <span className="db-bar-gap" />
                <button
                  className="icon-button small"
                  aria-label="上一页"
                  disabled={!result || page === 0 || running}
                  onClick={() => void turnPage(-1)}
                >
                  ‹
                </button>
                <span className="db-meta">{page + 1}</span>
                <button
                  className="icon-button small"
                  aria-label="下一页"
                  disabled={!result || running || !result.truncated}
                  onClick={() => void turnPage(1)}
                >
                  ›
                </button>
              </div>
            ) : null}
            {error ? <div className="db-error">{error}</div> : null}
            {columns.length ? (
            <div className="db-grid" ref={gridRef}>
              {columns.length ? (
                <div className="db-sheet" style={{ minWidth: columns.length * 128 }}>
                  <div className="db-cols" style={{ gridTemplateColumns: template }}>
                    {columns.map((column, index) => (
                      <button
                        key={column}
                        onMouseDown={(event) => event.preventDefault()}
                        onClick={() => sqlEditor.current?.insert(column)}
                      >
                        {column}
                      </button>
                    ))}
                  </div>
                  <div style={{ height: gridVirtual.getTotalSize(), position: 'relative' }}>
                    {gridVirtual.getVirtualItems().map((item) => {
                      const row = rows[item.index] ?? []
                      return (
                        <div
                          key={item.key}
                          className="db-row"
                          style={{
                            transform: `translateY(${item.start}px)`,
                            gridTemplateColumns: template
                          }}
                        >
                          {columns.map((column, index) => {
                            const value = row[index]
                            const text = cellText(value)
                            const link = foreign.find(
                              (item) => item.column.toLowerCase() === column.toLowerCase()
                            )
                            return (
                              <span
                                key={column}
                                className={`${value == null ? 'is-null' : ''} ${link ? 'is-fk' : ''}`}
                                title={link ? `打开 ${link.refTable}.${link.refColumn}` : text}
                                onClick={() => {
                                  if (!link || value == null || !activeTable) return
                                  void follow(activeTable, column, text)
                                }}
                                onDoubleClick={() => {
                                  if (value == null) return
                                  setCell({ title: column, text })
                                }}
                              >
                                {value == null ? 'null' : text}
                              </span>
                            )
                          })}
                        </div>
                      )
                    })}
                  </div>
                </div>
              ) : null}
            </div>
            ) : null}
          </>
        )}
        {cell ? (
          <button className="db-cell-view" onClick={() => setCell(null)}>
            <span className="db-cell-card" onClick={(event) => event.stopPropagation()}>
              <span className="db-cell-title">{cell.title}</span>
              <pre>{cell.text}</pre>
            </span>
          </button>
        ) : null}
      </section>
    </div>
  )
}
