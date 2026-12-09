import { create } from 'zustand'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { AppMode, GitCommit, SearchMatch, SearchOptions, SearchResult } from '@shared/types'
import { api } from '@/lib/api'
import { loadJson, saveJson } from '@/lib/persist'
import { applyTheme, loadTheme, type Theme } from '@/lib/theme'
import { setEditorTheme } from '@/lib/monaco'

export type PaletteMode = 'files' | 'commands' | 'symbols' | 'workspace' | 'line' | 'recent'
export type ToastKind = 'info' | 'success' | 'error'

export interface Toast {
  id: number
  message: string
  kind: ToastKind
}

export interface ContextMenuItem {
  label?: string
  shortcut?: string
  icon?: string
  danger?: boolean
  disabled?: boolean
  separator?: boolean
  action?: () => void
}

interface SearchState {
  query: string
  caseSensitive: boolean
  wholeWord: boolean
  regex: boolean
  include: string
  exclude: string
  showFilters: boolean
  results: SearchResult | null
  loading: boolean
  error: string | null
  collapsed: Record<string, boolean>
}

export interface ReferenceGroup {
  heading: string
  matches: SearchMatch[]
}

export interface HistoryPeek {
  open: boolean
  title: string
  loading: boolean
  error: string | null
  commits: GitCommit[]
  path: string
  repoRoot: string
  repoPath: string
}

interface ReferencesState {
  open: boolean
  word: string
  matches: SearchMatch[]
  groups: ReferenceGroup[]
  loading: boolean
  truncated: boolean
  height: number
}

interface UiState {
  mode: AppMode
  theme: Theme
  sidebarOpen: boolean
  /// 专注模式：只留代码，藏起标题栏、侧栏、标签栏和状态栏，并进入全屏。
  zenMode: boolean
  sidebarWidth: number
  paletteOpen: boolean
  paletteMode: PaletteMode
  paletteQuery: string
  searchOpen: boolean
  searchFocusNonce: number
  search: SearchState
  references: ReferencesState
  history: HistoryPeek
  shortcutsOpen: boolean
  workspaceMenuOpen: boolean
  contextMenu: { x: number; y: number; items: ContextMenuItem[] } | null
  toasts: Toast[]
  setMode: (mode: AppMode) => void
  toggleZenMode: () => void
  setZenMode: (zen: boolean) => void
  toggleTheme: () => void
  toggleSidebar: () => void
  setSidebarWidth: (width: number) => void
  openPalette: (mode: PaletteMode, query?: string) => void
  closePalette: () => void
  setPaletteQuery: (query: string) => void
  openSearch: (query?: string) => void
  closeSearch: () => void
  setSearchQuery: (query: string) => void
  setSearchOption: (key: 'caseSensitive' | 'wholeWord' | 'regex', value: boolean) => void
  setSearchGlob: (key: 'include' | 'exclude', value: string) => void
  toggleSearchFilters: () => void
  runSearch: () => Promise<void>
  clearSearch: () => void
  resetSearchForWorkspace: () => void
  toggleGroup: (file: string) => void
  openReferences: (word: string, matches: SearchMatch[], truncated?: boolean) => void
  openHierarchy: (word: string, groups: ReferenceGroup[]) => void
  closeReferences: () => void
  setReferencesHeight: (height: number) => void
  openHistory: (peek: Pick<HistoryPeek, 'title' | 'path' | 'repoRoot' | 'repoPath'>) => void
  showHistory: (commits: GitCommit[]) => void
  failHistory: (error: string) => void
  closeHistory: () => void
  setShortcutsOpen: (open: boolean) => void
  setWorkspaceMenuOpen: (open: boolean) => void
  openContextMenu: (x: number, y: number, items: ContextMenuItem[]) => void
  closeContextMenu: () => void
  showToast: (message: string, kind?: ToastKind) => void
  dismissToast: (id: number) => void
}

const savedWidth = loadJson<number>('glance:sidebarWidth', 268)
const savedSearch = loadJson<Partial<SearchState>>('glance:searchOptions', {})

let searchRequestId = 0
let toastId = 0
// 进专注模式前窗口本来就是全屏的话，退出时不要把它踢出全屏。
let zenWasFullscreen = false
// 刚切换过全屏的 1.5 秒内不信任 isFullscreen()，动画过程中读到的还是旧状态。
let zenToggledAt = 0

export function zenModeJustToggled(): boolean {
  return Date.now() - zenToggledAt < 1500
}

function syncWindowFullscreen(next: boolean): void {
  try {
    const window = getCurrentWindow()
    if (next) {
      void window
        .isFullscreen()
        .then((fullscreen) => {
          zenWasFullscreen = fullscreen
          if (!fullscreen) return window.setFullscreen(true)
        })
        .catch(() => undefined)
    } else if (!zenWasFullscreen) {
      void window.setFullscreen(false).catch(() => undefined)
    }
  } catch {
    // 测试环境没有 Tauri 窗口对象。
  }
}

export const useUiStore = create<UiState>((set, get) => ({
  mode: 'code',
  theme: loadTheme(),
  sidebarOpen: true,
  zenMode: false,
  sidebarWidth: Math.min(440, Math.max(220, savedWidth)),
  paletteOpen: false,
  paletteMode: 'files',
  paletteQuery: '',
  searchOpen: false,
  searchFocusNonce: 0,
  search: {
    query: '',
    caseSensitive: savedSearch.caseSensitive ?? false,
    wholeWord: savedSearch.wholeWord ?? false,
    regex: savedSearch.regex ?? false,
    include: savedSearch.include ?? '',
    exclude: savedSearch.exclude ?? '',
    showFilters: false,
    results: null,
    loading: false,
    error: null,
    collapsed: {}
  },
  references: {
    open: false,
    word: '',
    matches: [],
    groups: [],
    loading: false,
    truncated: false,
    height: 238
  },
  history: {
    open: false,
    title: '',
    loading: false,
    error: null,
    commits: [],
    path: '',
    repoRoot: '',
    repoPath: ''
  },
  shortcutsOpen: false,
  workspaceMenuOpen: false,
  contextMenu: null,
  toasts: [],
  setMode: (mode) => set({ mode, searchOpen: false }),
  toggleZenMode: () => {
    const zen = !get().zenMode
    zenToggledAt = Date.now()
    set({ zenMode: zen })
    syncWindowFullscreen(zen)
    if (zen) get().showToast('专注模式：Esc 退出', 'info')
  },
  setZenMode: (zen) => {
    if (get().zenMode === zen) return
    zenToggledAt = Date.now()
    set({ zenMode: zen })
    syncWindowFullscreen(zen)
  },
  toggleTheme: () => {
    const theme: Theme = get().theme === 'dark' ? 'light' : 'dark'
    applyTheme(theme)
    setEditorTheme(theme)
    saveJson('glance:theme', theme)
    set({ theme })
  },
  toggleSidebar: () => set((state) => ({ sidebarOpen: !state.sidebarOpen })),
  setSidebarWidth: (width) => {
    const clamped = Math.min(440, Math.max(220, width))
    set({ sidebarWidth: clamped })
    saveJson('glance:sidebarWidth', clamped)
  },
  openPalette: (mode, query = '') =>
    set({ paletteOpen: true, paletteMode: mode, paletteQuery: query }),
  closePalette: () => set({ paletteOpen: false, paletteQuery: '' }),
  setPaletteQuery: (query) => set({ paletteQuery: query }),
  openSearch: (query) =>
    set((state) => ({
      searchOpen: true,
      searchFocusNonce: state.searchFocusNonce + 1,
      search: {
        ...state.search,
        query: query ?? state.search.query
      }
    })),
  closeSearch: () => set({ searchOpen: false }),
  setSearchQuery: (query) => set((state) => ({ search: { ...state.search, query } })),
  setSearchOption: (key, value) => {
    const search = { ...get().search, [key]: value }
    set({ search })
    saveJson('glance:searchOptions', {
      caseSensitive: search.caseSensitive,
      wholeWord: search.wholeWord,
      regex: search.regex,
      include: search.include,
      exclude: search.exclude
    })
  },
  setSearchGlob: (key, value) => {
    const search = { ...get().search, [key]: value }
    set({ search })
    saveJson('glance:searchOptions', {
      caseSensitive: search.caseSensitive,
      wholeWord: search.wholeWord,
      regex: search.regex,
      include: search.include,
      exclude: search.exclude
    })
  },
  toggleSearchFilters: () =>
    set((state) => ({ search: { ...state.search, showFilters: !state.search.showFilters } })),
  runSearch: async () => {
    const state = get().search
    // 清空输入也要作废在途请求并取消后端搜索，否则旧结果会在清空之后重新冒出来。
    const id = ++searchRequestId
    if (id > 1) void api.files.cancelSearch(id - 1)
    if (!state.query.trim()) {
      set({ search: { ...state, results: null, error: null, loading: false } })
      return
    }
    set({ search: { ...state, loading: true, error: null } })
    const options: SearchOptions = {
      query: state.query,
      caseSensitive: state.caseSensitive,
      wholeWord: state.wholeWord,
      regex: state.regex,
      include: state.include,
      exclude: state.exclude
    }
    try {
      const result = await api.files.search(id, options)
      if (id !== searchRequestId) return
      set({
        search: {
          ...get().search,
          results: result,
          loading: false,
          error: result.error
        }
      })
    } catch (error) {
      if (id !== searchRequestId) return
      set({
        search: {
          ...get().search,
          loading: false,
          error: error instanceof Error ? error.message : String(error)
        }
      })
    }
  },
  clearSearch: () =>
    set((state) => ({
      search: {
        ...state.search,
        query: '',
        results: null,
        error: null,
        loading: false,
        collapsed: {}
      }
    })),
  // 切换工作区：作废在途请求并清空结果，旧仓库的路径不能出现在新工作区。
  resetSearchForWorkspace: () => {
    ++searchRequestId
    set((state) => ({
      search: {
        ...state.search,
        results: null,
        error: null,
        loading: false,
        collapsed: {}
      }
    }))
  },
  toggleGroup: (file) =>
    set((state) => ({
      search: {
        ...state.search,
        collapsed: {
          ...state.search.collapsed,
          [file]: !state.search.collapsed[file]
        }
      }
    })),
  openReferences: (word, matches, truncated = false) =>
    set((state) => ({
      history: { ...state.history, open: false },
      references: {
        ...state.references,
        open: true,
        word,
        matches,
        groups: [],
        truncated,
        loading: false
      }
    })),
  openHierarchy: (word, groups) =>
    set((state) => ({
      history: { ...state.history, open: false },
      references: {
        ...state.references,
        open: true,
        word,
        matches: [],
        groups,
        truncated: false,
        loading: false
      }
    })),
  closeReferences: () =>
    set((state) => ({ references: { ...state.references, open: false } })),
  openHistory: (peek) =>
    set((state) => ({
      references: { ...state.references, open: false },
      history: {
        ...state.history,
        ...peek,
        open: true,
        loading: true,
        error: null,
        commits: []
      }
    })),
  showHistory: (commits) =>
    set((state) => ({ history: { ...state.history, loading: false, error: null, commits } })),
  failHistory: (error) =>
    set((state) => ({ history: { ...state.history, loading: false, error, commits: [] } })),
  closeHistory: () => set((state) => ({ history: { ...state.history, open: false } })),
  setReferencesHeight: (height) =>
    set((state) => ({
      references: { ...state.references, height: Math.min(480, Math.max(140, height)) }
    })),
  setShortcutsOpen: (shortcutsOpen) => set({ shortcutsOpen }),
  setWorkspaceMenuOpen: (workspaceMenuOpen) => set({ workspaceMenuOpen }),
  openContextMenu: (x, y, items) => set({ contextMenu: { x, y, items } }),
  closeContextMenu: () => set({ contextMenu: null }),
  showToast: (message, kind = 'info') => {
    const id = ++toastId
    set((state) => ({ toasts: [...state.toasts.slice(-2), { id, message, kind }] }))
    setTimeout(() => {
      set((state) => ({ toasts: state.toasts.filter((toast) => toast.id !== id) }))
    }, 2800)
  },
  dismissToast: (id) =>
    set((state) => ({ toasts: state.toasts.filter((toast) => toast.id !== id) }))
}))
