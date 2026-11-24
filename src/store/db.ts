import { create } from 'zustand'
import type { DbConnection, DbQueryResult, DbTable } from '@shared/types'
import { api } from '@/lib/api'
import { loadJson, saveJson } from '@/lib/persist'
import { PageBook } from './dbPages'

export interface DbDraft {
  id?: string
  name: string
  kind: DbConnection['kind']
  host: string
  port: number
  user: string
  database: string
}

export const emptyDraft = (): DbDraft => ({
  name: '',
  kind: 'mysql',
  host: '127.0.0.1',
  port: 3306,
  user: 'root',
  database: ''
})

const LAST_CONNECTION_KEY = 'glance:db:lastConnection'
const PAGE_SIZE = 200
const QUERY_PAGE = 500

let pagedQuery: { sql: string; size: number } | null = null
const pages = new PageBook<DbQueryResult>(6)

function dropPages(): void {
  pages.invalidate('')
  pagedQuery = null
}

function tablePageKey(id: string, name: string, page: number): string {
  return `${id}\0table\0${name}\0${page}`
}

function sqlPageKey(id: string, sql: string, page: number): string {
  return `${id}\0sql\0${sql}\0${page}`
}

async function release(cancel: boolean, id: string | null): Promise<void> {
  if (cancel && id) await api.db.cancel(id).catch(() => undefined)
}

function canPage(sql: string): boolean {
  const head = sql.replace(/^\s*(?:--[^\n]*\n|\/\*[\s\S]*?\*\/|#.*\n)*/g, '').trim()
  return /^(select|with)\b/i.test(head)
}

export function statementToRun(
  editorSql: string,
  selected?: string
): { execute: string; persist: string } {
  return { execute: (selected ?? editorSql).trim(), persist: editorSql }
}

function lastTableKey(id: string): string {
  return `glance:db:lastTable:${id}`
}

function sqlKey(id: string): string {
  return `glance:db:sql:${id}`
}

let sqlTimer: ReturnType<typeof setTimeout> | null = null
let requestSerial = 0

function rememberSql(id: string | null, sql: string): void {
  if (!id) return
  if (sqlTimer) clearTimeout(sqlTimer)
  sqlTimer = setTimeout(() => saveJson(sqlKey(id), sql), 250)
}

interface DbState {
  ready: boolean
  connections: DbConnection[]
  activeId: string | null
  connected: Set<string>
  connecting: boolean
  tables: DbTable[]
  tablesLoading: boolean
  sql: string
  result: DbQueryResult | null
  running: boolean
  cancelling: boolean
  error: string | null
  activeTable: string | null
  caption: string | null
  page: number
  load: () => Promise<void>
  save: (draft: DbDraft, password?: string) => Promise<void>
  remove: (id: string) => Promise<void>
  connect: (id: string) => Promise<void>
  selectTable: (table: DbTable, page?: number) => Promise<void>
  turnPage: (delta: number) => Promise<void>
  run: (sql?: string) => Promise<void>
  cancel: () => Promise<void>
  follow: (table: string, column: string, value: string) => Promise<void>
  setSql: (sql: string) => void
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

async function showTables(id: string): Promise<void> {
  useDbStore.setState({ tablesLoading: true })
  try {
    const tables = await api.db.tables(id)
    if (useDbStore.getState().activeId !== id) return
    useDbStore.setState({ tables, tablesLoading: false })
    const last = loadJson<string | null>(lastTableKey(id), null)
    const table = tables.find((item) => item.name === last)
    if (table) await useDbStore.getState().selectTable(table)
  } catch (error) {
    if (useDbStore.getState().activeId === id) {
      useDbStore.setState({ error: message(error), tables: [], tablesLoading: false })
    }
  }
}

export const useDbStore = create<DbState>((set, get) => ({
  ready: false,
  connections: [],
  activeId: null,
  connected: new Set<string>(),
  connecting: false,
  tables: [],
  tablesLoading: false,
  sql: '',
  result: null,
  running: false,
  cancelling: false,
  error: null,
  activeTable: null,
  caption: null,
  page: 0,

  load: async () => {
    try {
      const connections = await api.db.connections()
      set({ connections, ready: true })
      if (!get().activeId && connections.length) {
        const last = loadJson<string | null>(LAST_CONNECTION_KEY, null)
        const target = connections.find((conn) => conn.id === last) ?? connections[0]
        void get().connect(target.id)
      }
    } catch (error) {
      set({ ready: true, error: message(error) })
    }
  },

  save: async (draft, password) => {
    const conn = await api.db.save(
      {
        id: draft.id ?? '',
        name: draft.name,
        kind: draft.kind,
        host: draft.host,
        port: draft.port,
        user: draft.user,
        database: draft.database
      },
      password
    )
    const connections = await api.db.connections()
    set({ connections })
    await get().connect(conn.id)
  },

  remove: async (id) => {
    const current = get().activeId === id
    const cancel = current && pages.preemptUnless('\0')
    if (current) dropPages()
    if (cancel) await api.db.cancel(id).catch(() => undefined)
    await api.db.remove(id)
    const connected = new Set(get().connected)
    connected.delete(id)
    const connections = await api.db.connections()
    const activeId = get().activeId === id ? null : get().activeId
    set({
      connections,
      connected,
      activeId,
      tables: activeId ? get().tables : [],
      result: activeId ? get().result : null,
      activeTable: activeId ? get().activeTable : null,
      page: activeId ? get().page : 0,
      error: null
    })
    if (!activeId && connections[0]) void get().connect(connections[0].id)
  },

  connect: async (id) => {
    const previous = get().activeId
    const cancel = pages.preemptUnless('\0')
    dropPages()
    const serial = ++requestSerial
    saveJson(LAST_CONNECTION_KEY, id)
    const known = get().connected.has(id)
    set({
      running: false,
      cancelling: false,
      connecting: !known,
      activeId: id,
      error: null,
      result: null,
      activeTable: null,
      caption: null,
      page: 0,
      tables: [],
      sql: loadJson<string>(sqlKey(id), '')
    })
    if (cancel && previous) await api.db.cancel(previous).catch(() => undefined)
    if (serial !== requestSerial || get().activeId !== id) return
    try {
      if (!known) {
        await api.db.connect(id)
        const connected = new Set(get().connected)
        connected.add(id)
        set({ connected })
      }
      await showTables(id)
    } catch (error) {
      if (get().activeId === id) set({ error: message(error) })
    } finally {
      set({ connecting: false })
    }
  },

  selectTable: async (table, page = 0) => {
    const { activeId, connected, running } = get()
    if (!activeId || !connected.has(activeId) || running) return
    saveJson(lastTableKey(activeId), table.name)
    const offset = page * PAGE_SIZE
    pagedQuery = null
    const key = tablePageKey(activeId, table.name, page)
    const serial = ++requestSerial
    const cancel = pages.preemptUnless(key)
    if (page === 0) pages.invalidate(`${activeId}\0table\0${table.name}\0`)
    const cached = page === 0 ? undefined : pages.peek(key)
    const sameTable = get().activeTable === table.name
    set({
      error: null,
      activeTable: table.name,
      caption: null,
      page,
      cancelling: false,
      running: !cached,
      result: cached ?? (sameTable ? get().result : null)
    })
    const prefetchFollowing = (from: DbQueryResult) => {
      if (!from.truncated) return
      const nextPage = page + 1
      pages.prefetch(tablePageKey(activeId, table.name, nextPage), () =>
        api.db.tableRows(activeId, table.name, PAGE_SIZE, nextPage * PAGE_SIZE)
      )
    }
    if (cached) {
      prefetchFollowing(cached)
      if (cancel) void api.db.cancel(activeId)
      return
    }
    try {
      await release(cancel, activeId)
      if (serial !== requestSerial) return
      const result = await pages.share(
        key,
        () => api.db.tableRows(activeId, table.name, PAGE_SIZE, offset),
        page === 0
      )
      if (serial !== requestSerial) return
      set({ result })
      prefetchFollowing(result)
    } catch (error) {
      if (serial !== requestSerial) return
      set({ error: get().cancelling ? null : message(error) })
    } finally {
      if (serial === requestSerial) set({ running: false, cancelling: false })
    }
  },

  turnPage: async (delta) => {
    const { activeId, activeTable, page, tables, running, result, connected } = get()
    if (!activeId || !connected.has(activeId) || running || !result) return
    if (delta > 0 && !result.truncated) return
    const next = page + delta
    if (next < 0) return
    if (activeTable) {
      const table = tables.find((item) => item.name === activeTable)
      if (table) await get().selectTable(table, next)
      return
    }
    const query = pagedQuery
    if (!query) return
    const key = sqlPageKey(activeId, query.sql, next)
    const serial = ++requestSerial
    const cancel = pages.preemptUnless(key)
    const cached = pages.peek(key)
    set({
      error: null,
      page: next,
      cancelling: false,
      running: !cached,
      result: cached ?? result
    })
    const prefetchFollowing = (from: DbQueryResult) => {
      if (!from.truncated) return
      const after = next + 1
      pages.prefetch(sqlPageKey(activeId, query.sql, after), () =>
        api.db.query(activeId, query.sql, query.size, after * query.size)
      )
    }
    if (cached) {
      prefetchFollowing(cached)
      if (cancel) void api.db.cancel(activeId)
      return
    }
    try {
      await release(cancel, activeId)
      if (serial !== requestSerial) return
      const pageResult = await pages.share(key, () =>
        api.db.query(activeId, query.sql, query.size, next * query.size)
      )
      if (serial !== requestSerial) return
      set({ result: pageResult })
      prefetchFollowing(pageResult)
    } catch (error) {
      if (serial !== requestSerial) return
      set({ error: get().cancelling ? null : message(error), page })
    } finally {
      if (serial === requestSerial) set({ running: false, cancelling: false })
    }
  },

  run: async (sqlOverride) => {
    const { activeId, connected, running } = get()
    if (!activeId || !connected.has(activeId) || running) return
    const text = statementToRun(get().sql, sqlOverride)
    if (!text.execute) return
    rememberSql(activeId, text.persist)
    const pageable = canPage(text.execute)
    pagedQuery = pageable ? { sql: text.execute, size: QUERY_PAGE } : null
    const key = sqlPageKey(activeId, text.execute, 0)
    const serial = ++requestSerial
    const cancel = pages.preemptUnless(key)
    pages.invalidate(`${activeId}\0sql\0${text.execute}\0`)
    set({ running: true, error: null, activeTable: null, caption: null, page: 0, cancelling: false, result: null })
    try {
      await release(cancel, activeId)
      if (serial !== requestSerial) return
      const result = await pages.share(
        key,
        () => api.db.query(activeId, text.execute, QUERY_PAGE, 0),
        true
      )
      if (serial !== requestSerial) return
      set({ result })
      if (result.truncated && pagedQuery) {
        pages.prefetch(sqlPageKey(activeId, text.execute, 1), () =>
          api.db.query(activeId, text.execute, QUERY_PAGE, QUERY_PAGE)
        )
      }
    } catch (error) {
      if (serial !== requestSerial) return
      set({ error: get().cancelling ? null : message(error) })
    } finally {
      if (serial === requestSerial) set({ running: false, cancelling: false })
    }
  },

  cancel: async () => {
    const { activeId, running } = get()
    if (!activeId || !running) return
    pages.discardPending()
    set({ cancelling: true })
    await api.db.cancel(activeId).catch(() => undefined)
  },

  follow: async (table, column, value) => {
    const { activeId, connected, running } = get()
    if (!activeId || !connected.has(activeId) || running || !value) return
    const serial = ++requestSerial
    const cancel = pages.preemptUnless('\0')
    dropPages()
    set({ running: true, error: null, activeTable: null, page: 0, cancelling: false, caption: null })
    try {
      await release(cancel, activeId)
      if (serial !== requestSerial) return
      const result = await api.db.follow(activeId, table, column, value)
      if (serial !== requestSerial) return
      set({ result, caption: `${table}.${column} = ${value}` })
    } catch (error) {
      if (serial !== requestSerial) return
      set({ error: message(error) })
    } finally {
      if (serial === requestSerial) set({ running: false, cancelling: false })
    }
  },

  setSql: (sql) => {
    set({ sql })
    rememberSql(get().activeId, sql)
  }
}))
