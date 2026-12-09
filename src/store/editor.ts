import { create } from 'zustand'
import { basename } from '@/lib/path'
import { loadJson, saveJson } from '@/lib/persist'

export interface Tab {
  id: string
  path: string
  title: string
  pinned: boolean
  revision?: string
  repoRoot?: string
  repoPath?: string
}

export interface RevealRequest {
  tabId: string
  line: number
  column: number
  endLine?: number
  endColumn?: number
  nonce: number
}

interface HistoryEntry {
  path: string
  line: number
  column: number
  tabId: string
  revision?: string
  repoRoot?: string
  repoPath?: string
}

export interface OpenFileOptions {
  line?: number
  column?: number
  endLine?: number
  endColumn?: number
  pin?: boolean
  preview?: boolean
  revision?: string
  repoRoot?: string
  repoPath?: string
  fromHistory?: boolean
  fromNavigation?: boolean
}

export interface TabPosition {
  line: number
  column: number
}

interface PersistedEditor {
  tabs: Array<{
    path: string
    pinned: boolean
    revision?: string
    repoRoot?: string
    repoPath?: string
  }>
  activeTabId: string | null
  recentFiles: string[]
  positions?: Record<string, TabPosition>
}

interface EditorState {
  workspacePath: string | null
  tabs: Tab[]
  activeTabId: string | null
  previewTabId: string | null
  recentFiles: string[]
  positions: Record<string, TabPosition>
  fontSize: number
  wordWrap: boolean
  minimap: boolean
  blameEnabled: boolean
  reveal: RevealRequest | null
  cursor: { line: number; column: number }
  // cursor 属于哪个标签：新标签还在加载时 cursor 仍是上一个标签的，不能当作它的位置。
  cursorTabId: string | null
  encoding: string | null
  history: HistoryEntry[]
  historyIndex: number
  enterWorkspace: (path: string) => void
  openFile: (path: string, options?: OpenFileOptions) => void
  closeTab: (id: string) => void
  closeOtherTabs: (id: string) => void
  closeAllTabs: () => void
  pinTab: (id: string) => void
  activateTab: (id: string) => void
  cycleTab: (delta: number) => void
  reorderTab: (from: number, to: number) => void
  navigateBack: () => void
  navigateForward: () => void
  setCursor: (line: number, column: number) => void
  setEncoding: (encoding: string | null) => void
  setReveal: (tabId: string, line: number, column: number, endLine?: number, endColumn?: number) => void
  clearReveal: () => void
  setFontSize: (size: number) => void
  toggleWordWrap: () => void
  toggleMinimap: () => void
  toggleBlame: () => void
  reset: () => void
}

const prefs = loadJson<{
  fontSize: number
  wordWrap: boolean
  minimap: boolean
  blameEnabled: boolean
}>('glance:editorPrefs', {
  fontSize: 13,
  wordWrap: false,
  minimap: true,
  blameEnabled: true
})

// Blame 之前是默认关闭的可选项：老用户存下的 false 不代表主动拒绝，
// 这里迁移一次为默认开启，之后仍然尊重用户自己的开关。
if (prefs.blameEnabled === false && !loadJson('glance:blameDefaulted', false)) {
  prefs.blameEnabled = true
  saveJson('glance:editorPrefs', prefs)
  saveJson('glance:blameDefaulted', true)
}

let revealNonce = 0
let persistTimer: ReturnType<typeof setTimeout> | null = null

function tabId(path: string, revision?: string): string {
  return revision ? `${path}@${revision}` : path
}

function titleFor(path: string, revision?: string): string {
  const name = basename(path)
  return revision ? `${name} @ ${revision.slice(0, 7)}` : name
}

let cursorFrame = 0
let cursorPending: { line: number; column: number } | null = null

export const useEditorStore = create<EditorState>((set, get) => {
  const persist = (): void => {
    if (persistTimer) clearTimeout(persistTimer)
    persistTimer = setTimeout(() => {
      const state = get()
      if (!state.workspacePath) return
      const data: PersistedEditor = {
        tabs: state.tabs.map((tab) => ({
          path: tab.path,
          pinned: tab.pinned,
          revision: tab.revision,
          repoRoot: tab.repoRoot,
          repoPath: tab.repoPath
        })),
        activeTabId: state.activeTabId,
        recentFiles: state.recentFiles,
        positions: Object.fromEntries(
          Object.entries(state.positions).filter(([id]) =>
            state.tabs.some((tab) => tab.id === id)
          )
        )
      }
      saveJson(`glance:editor:${state.workspacePath}`, data)
    }, 180)
  }

  const addRecent = (path: string): void => {
    set((state) => ({
      recentFiles: [path, ...state.recentFiles.filter((item) => item !== path)].slice(0, 20)
    }))
  }

  const pushHistory = (entry: HistoryEntry): void => {
    set((state) => {
      const current = state.history[state.historyIndex]
      if (
        current &&
        current.path === entry.path &&
        current.line === entry.line &&
        current.column === entry.column &&
        current.revision === entry.revision
      ) {
        return state
      }
      const history = state.history.slice(0, state.historyIndex + 1)
      history.push(entry)
      const trimmed = history.slice(-100)
      return { history: trimmed, historyIndex: trimmed.length - 1 }
    })
  }

  // 历史条目记录的是打开时的位置；离开前把用户实际停留的光标写回，后退才会回到离开处。
  const saveCursorToHistory = (): void => {
    const { history, historyIndex, activeTabId, cursor, cursorTabId } = get()
    const entry = history[historyIndex]
    if (!entry || entry.tabId !== activeTabId || cursorTabId !== activeTabId) return
    if (entry.line === cursor.line && entry.column === cursor.column) return
    const next = history.slice()
    next[historyIndex] = { ...entry, line: cursor.line, column: cursor.column }
    set({ history: next })
  }

  const savePrefs = (): void => {
    const state = get()
    saveJson('glance:editorPrefs', {
      fontSize: state.fontSize,
      wordWrap: state.wordWrap,
      minimap: state.minimap,
      blameEnabled: state.blameEnabled
    })
  }

  return {
    workspacePath: null,
    tabs: [],
    activeTabId: null,
    previewTabId: null,
    recentFiles: [],
    positions: {},
    fontSize: Math.min(22, Math.max(10, prefs.fontSize || 13)),
    wordWrap: Boolean(prefs.wordWrap),
    minimap: prefs.minimap !== false,
    blameEnabled: Boolean(prefs.blameEnabled),
    reveal: null,
    cursor: { line: 1, column: 1 },
    cursorTabId: null,
    encoding: null,
    history: [],
    historyIndex: -1,
    enterWorkspace: (path) => {
      if (get().workspacePath === path) return
      const saved = loadJson<PersistedEditor | null>(`glance:editor:${path}`, null)
      const tabs: Tab[] = (saved?.tabs ?? [])
        .filter((tab) => Boolean(tab.path))
        .map((tab) => ({
          id: tabId(tab.path, tab.revision),
          path: tab.path,
          title: titleFor(tab.path, tab.revision),
          pinned: Boolean(tab.pinned),
          revision: tab.revision,
          repoRoot: tab.repoRoot,
          repoPath: tab.repoPath
        }))
      const activeTabId =
        saved?.activeTabId && tabs.some((tab) => tab.id === saved.activeTabId)
          ? saved.activeTabId
          : tabs[0]?.id ?? null
      set({
        workspacePath: path,
        tabs,
        activeTabId,
        previewTabId: null,
        recentFiles: saved?.recentFiles ?? [],
        positions: saved?.positions ?? {},
        history: [],
        historyIndex: -1,
        reveal: null,
        cursor: { line: 1, column: 1 },
        cursorTabId: null
      })
    },
    openFile: (path, options = {}) => {
      if (!options.fromHistory) saveCursorToHistory()
      const state = get()
      const id = tabId(path, options.revision)
      const existing = state.tabs.find((tab) => tab.id === id)
      if (existing) {
        const tabs = options.pin
          ? state.tabs.map((tab) => (tab.id === id ? { ...tab, pinned: true } : tab))
          : state.tabs
        set({
          tabs,
          activeTabId: id,
          previewTabId: options.pin ? (state.previewTabId === id ? null : state.previewTabId) : state.previewTabId
        })
        if (options.line) {
          get().setReveal(id, options.line, options.column ?? 1, options.endLine, options.endColumn)
        }
        addRecent(path)
        if (!options.fromHistory) {
          pushHistory({
            path,
            line: options.line ?? 1,
            column: options.column ?? 1,
            tabId: id,
            revision: options.revision,
            repoRoot: options.repoRoot,
            repoPath: options.repoPath
          })
        }
        persist()
        return
      }

      const tab: Tab = {
        id,
        path,
        title: titleFor(path, options.revision),
        pinned: Boolean(options.pin),
        revision: options.revision,
        repoRoot: options.repoRoot,
        repoPath: options.repoPath
      }
      let tabs = state.tabs
      let previewTabId = state.previewTabId
      if (options.preview && state.previewTabId) {
        const previewIndex = tabs.findIndex((item) => item.id === state.previewTabId)
        if (previewIndex >= 0) {
          tabs = tabs.map((item, index) => (index === previewIndex ? tab : item))
          previewTabId = id
        } else {
          tabs = [...tabs, tab]
          previewTabId = id
        }
      } else {
        tabs = [...tabs, tab]
        if (options.preview) previewTabId = id
      }
      set({
        tabs,
        activeTabId: id,
        previewTabId,
        reveal: options.line
          ? {
              tabId: id,
              line: options.line,
              column: options.column ?? 1,
              endLine: options.endLine,
              endColumn: options.endColumn,
              nonce: ++revealNonce
            }
          : null
      })
      addRecent(path)
      if (!options.fromHistory) {
        pushHistory({
          path,
          line: options.line ?? 1,
          column: options.column ?? 1,
          tabId: id,
          revision: options.revision,
          repoRoot: options.repoRoot,
          repoPath: options.repoPath
        })
      }
      persist()
    },
    closeTab: (id) => {
      const state = get()
      const index = state.tabs.findIndex((tab) => tab.id === id)
      if (index < 0) return
      const tabs = state.tabs.filter((tab) => tab.id !== id)
      let activeTabId = state.activeTabId
      if (activeTabId === id) {
        activeTabId = tabs[index]?.id ?? tabs[index - 1]?.id ?? null
      }
      set({
        tabs,
        activeTabId,
        previewTabId: state.previewTabId === id ? null : state.previewTabId,
        reveal: state.reveal?.tabId === id ? null : state.reveal
      })
      persist()
    },
    closeOtherTabs: (id) => {
      const state = get()
      const target = state.tabs.find((tab) => tab.id === id)
      if (!target) return
      set({
        tabs: [target],
        activeTabId: id,
        previewTabId: state.previewTabId === id ? id : null,
        reveal: state.reveal?.tabId === id ? state.reveal : null,
        positions: id in state.positions ? { [id]: state.positions[id] } : {}
      })
      persist()
    },
    closeAllTabs: () => {
      set({ tabs: [], activeTabId: null, previewTabId: null, reveal: null })
      persist()
    },
    pinTab: (id) => {
      set((state) => ({
        tabs: state.tabs.map((tab) => (tab.id === id ? { ...tab, pinned: true } : tab)),
        previewTabId: state.previewTabId === id ? null : state.previewTabId
      }))
      persist()
    },
    activateTab: (id) => {
      if (!get().tabs.some((tab) => tab.id === id)) return
      set({ activeTabId: id })
      persist()
    },
    cycleTab: (delta) => {
      const state = get()
      if (!state.tabs.length) return
      const index = state.tabs.findIndex((tab) => tab.id === state.activeTabId)
      const next = (index + delta + state.tabs.length) % state.tabs.length
      set({ activeTabId: state.tabs[next].id })
      persist()
    },
    reorderTab: (from, to) => {
      const state = get()
      if (from === to || from < 0 || to < 0 || from >= state.tabs.length || to >= state.tabs.length) return
      const tabs = [...state.tabs]
      const [tab] = tabs.splice(from, 1)
      tabs.splice(to, 0, tab)
      set({ tabs })
      persist()
    },
    navigateBack: () => {
      const state = get()
      if (state.historyIndex <= 0) return
      saveCursorToHistory()
      const index = state.historyIndex - 1
      const entry = state.history[index]
      set({ historyIndex: index })
      get().openFile(entry.path, {
        line: entry.line,
        column: entry.column,
        pin: true,
        revision: entry.revision,
        repoRoot: entry.repoRoot,
        repoPath: entry.repoPath,
        fromHistory: true
      })
    },
    navigateForward: () => {
      const state = get()
      if (state.historyIndex >= state.history.length - 1) return
      saveCursorToHistory()
      const index = state.historyIndex + 1
      const entry = state.history[index]
      set({ historyIndex: index })
      get().openFile(entry.path, {
        line: entry.line,
        column: entry.column,
        pin: true,
        revision: entry.revision,
        repoRoot: entry.repoRoot,
        repoPath: entry.repoPath,
        fromHistory: true
      })
    },
    setCursor: (line, column) => {
      const { cursor: current, cursorTabId, activeTabId } = get()
      if (current.line === line && current.column === column && cursorTabId === activeTabId) return
      cursorPending = { line, column }
      if (cursorFrame) return
      cursorFrame = requestAnimationFrame(() => {
        cursorFrame = 0
        const next = cursorPending
        cursorPending = null
        if (!next) return
        const state = get()
        const active = state.activeTabId
        if (
          state.cursor.line === next.line &&
          state.cursor.column === next.column &&
          state.cursorTabId === active
        ) {
          return
        }
        set({
          cursor: next,
          cursorTabId: active,
          positions: active ? { ...state.positions, [active]: next } : state.positions
        })
        persist()
      })
    },
    setEncoding: (encoding) => {
      if (get().encoding !== encoding) set({ encoding })
    },
    setReveal: (tabId, line, column, endLine, endColumn) =>
      set({
        reveal: {
          tabId,
          line,
          column,
          endLine,
          endColumn,
          nonce: ++revealNonce
        }
      }),
    clearReveal: () => set({ reveal: null }),
    setFontSize: (size) => {
      set({ fontSize: Math.min(22, Math.max(10, size)) })
      savePrefs()
    },
    toggleWordWrap: () => {
      set((state) => ({ wordWrap: !state.wordWrap }))
      savePrefs()
    },
    toggleMinimap: () => {
      set((state) => ({ minimap: !state.minimap }))
      savePrefs()
    },
    toggleBlame: () => {
      set((state) => ({ blameEnabled: !state.blameEnabled }))
      savePrefs()
    },
    reset: () => {
      set({
        workspacePath: null,
        tabs: [],
        activeTabId: null,
        previewTabId: null,
        recentFiles: [],
        positions: {},
        history: [],
        historyIndex: -1,
        reveal: null,
        cursor: { line: 1, column: 1 },
        cursorTabId: null,
        encoding: null
      })
    }
  }
})
