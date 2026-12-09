import { lazy, Suspense, useEffect, useRef, useState } from 'react'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { FolderOpen } from 'lucide-react'
import { ActivityRail } from './components/ActivityRail'
import { CodeView } from './components/CodeView'
import { CommandPalette } from './components/CommandPalette'
import { ContextMenu } from './components/ContextMenu'
const GitView = lazy(() => import('./components/GitView').then((mod) => ({ default: mod.GitView })))
import { ShortcutsOverlay } from './components/ShortcutsOverlay'
import { SearchOverlay } from './components/SearchOverlay'
import { Sidebar } from './components/Sidebar'
import { StatusBar } from './components/StatusBar'
import { TitleBar } from './components/TitleBar'
import { Toasts } from './components/Toasts'
import { Welcome } from './components/Welcome'
import { events } from './lib/api'
import { executeCommand } from './lib/executeCommand'
import { findReferences } from './lib/navigate'
import { openDroppedWithSync, syncWorkspace } from './lib/actions'
import { applyTheme } from './lib/theme'
import { invalidateLoadedModels, prefetchMonaco, setEditorTheme } from './lib/monaco'
import { basename, toRelative } from './lib/path'
import { isMac } from './lib/platform'
import { useEditorStore } from './store/editor'
import { takeGitStale, useGitStore, markGitStale } from './store/git'
import { useUiStore, zenModeJustToggled } from './store/ui'
import { useWorkspaceStore } from './store/workspace'

export default function App() {
  const bootstrapped = useWorkspaceStore((state) => state.bootstrapped)
  const workspace = useWorkspaceStore((state) => state.workspace)
  const pendingFile = useWorkspaceStore((state) => state.pendingFile)
  const mode = useUiStore((state) => state.mode)
  const theme = useUiStore((state) => state.theme)
  const sidebarOpen = useUiStore((state) => state.sidebarOpen)
  const zenMode = useUiStore((state) => state.zenMode)
  const activeTabId = useEditorStore((state) => state.activeTabId)
  const tabs = useEditorStore((state) => state.tabs)
  const [dragging, setDragging] = useState(false)
  const bootStarted = useRef(false)

  const activeTab = tabs.find((tab) => tab.id === activeTabId)

  useEffect(() => {
    applyTheme(theme)
    setEditorTheme(theme)
  }, [theme])

  useEffect(() => {
    // 用户用系统快捷键/绿灯退出全屏时，专注模式也跟着退出，不要留下没有标题栏的窗口。
    const window = getCurrentWindow()
    let unlisten: (() => void) | null = null
    void window
      .onResized(() => {
        if (!useUiStore.getState().zenMode || zenModeJustToggled()) return
        void window
          .isFullscreen()
          .then((fullscreen) => {
            if (!fullscreen) useUiStore.getState().setZenMode(false)
          })
          .catch(() => undefined)
      })
      .then((fn) => {
        unlisten = fn
      })
      .catch(() => undefined)
    return () => unlisten?.()
  }, [])

  useEffect(() => {
    // 专注模式是给代码用的；切到 Git 视图或关掉工作区就恢复常规布局。
    if ((mode !== 'code' || !workspace) && useUiStore.getState().zenMode) {
      useUiStore.getState().setZenMode(false)
    }
  }, [mode, workspace])

  useEffect(() => {
    if (mode !== 'code') return
    // SAFETY: 只在探测 Safari 的可选空闲回调，两个成员都声明为可选，缺了就走 setTimeout。
    const idle = (
      window as unknown as {
        requestIdleCallback?: (cb: () => void, options?: { timeout: number }) => number
        cancelIdleCallback?: (id: number) => void
      }
    ).requestIdleCallback
    const timer = window.setTimeout(() => prefetchMonaco(), 800)
    const id = idle?.(() => prefetchMonaco(), { timeout: 2000 })
    return () => {
      window.clearTimeout(timer)
      if (id != null) window.cancelIdleCallback?.(id)
    }
  }, [mode])

  useEffect(() => {
    if (bootStarted.current) return
    bootStarted.current = true
    void useWorkspaceStore
      .getState()
      .bootstrap()
      .then(() => {
        if (useWorkspaceStore.getState().workspace) syncWorkspace()
      })
  }, [])

  useEffect(() => {
    if (!workspace) return
    const editorWorkspace = useEditorStore.getState().workspacePath
    if (editorWorkspace !== workspace.path) syncWorkspace()
  }, [workspace?.path])

  useEffect(() => {
    if (!pendingFile || !workspace) return
    const relative = toRelative(pendingFile)
    useWorkspaceStore.getState().clearPendingFile()
    if (relative) {
      useEditorStore.getState().openFile(relative, { pin: true })
    }
  }, [pendingFile, workspace?.path])

  useEffect(() => {
    document.title = activeTab
      ? `${basename(activeTab.path)} — OnlyLook`
      : workspace
        ? `${workspace.name} — OnlyLook`
        : 'OnlyLook'
  }, [activeTab?.path, workspace?.name])

  useEffect(() => {
    let disposed = false
    const unlisteners: Array<() => void> = []
    const register = (promise: Promise<() => void>) => {
      void promise.then((unlisten) => {
        if (disposed) unlisten()
        else unlisteners.push(unlisten)
      })
    }

    register(
      events.onCommand((command) => {
        executeCommand(command.command, command.payload)
      })
    )
    register(
      events.onIndexStatus((status) => {
        useWorkspaceStore.getState().setIndexStatus(status)
      })
    )
    register(
      // 文件监听失效后界面不会再自动刷新，必须显式告诉用户，不能静默降级。
      events.onWatchError((message) => {
        useUiStore.getState().showToast(message, 'error')
      })
    )
    register(
      events.onWorkspaceChanged((event) => {
        useWorkspaceStore.getState().onFsChanged(event)
        // 编辑器不一定挂载着（Git 视图、没有标签），缓存的模型要在这里统一失效。
        invalidateLoadedModels(event.paths)
      })
    )
    register(
      events.onGitChanged((event) => {
        useWorkspaceStore.getState().scheduleStatusRefresh(event.roots)
        if (useUiStore.getState().mode === 'git') void useGitStore.getState().refreshLight()
        else markGitStale()
      })
    )

    return () => {
      disposed = true
      unlisteners.forEach((unlisten) => unlisten())
    }
  }, [])

  useEffect(() => {
    if (mode === 'git' && takeGitStale()) void useGitStore.getState().refreshLight()
  }, [mode])

  useEffect(() => {
    const onVisible = (): void => {
      if (document.visibilityState === 'visible') useWorkspaceStore.getState().flushStatusRefresh()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => document.removeEventListener('visibilitychange', onVisible)
  }, [])

  useEffect(() => {
    let unlisten: (() => void) | null = null
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === 'enter' || event.payload.type === 'over') {
          setDragging(true)
        } else if (event.payload.type === 'drop') {
          setDragging(false)
          const path = event.payload.paths[0]
          if (path) void openDroppedWithSync(path)
        } else {
          setDragging(false)
        }
      })
      .then((fn) => {
        unlisten = fn
      })
      .catch(() => {
        // Drag and drop is optional; the open dialog remains available.
      })
    return () => {
      unlisten?.()
    }
  }, [])

  useEffect(() => {
    const handler = (event: KeyboardEvent): void => {
      const mod = isMac ? event.metaKey : event.ctrlKey
      const key = event.key
      const lower = key.toLowerCase()
      const ui = useUiStore.getState()
      const editor = useEditorStore.getState()

      if (
        // 按住 Option 时 event.key 在 macOS 会变成组合字符（Option+F = ƒ），必须看 code。
        (isMac && event.altKey && event.metaKey && !event.shiftKey && event.code === 'KeyF') ||
        (!isMac && event.ctrlKey && event.shiftKey && key === 'F11')
      ) {
        event.preventDefault()
        // 这个监听只注册一次，不能闭包捕获首帧的 workspace（那时还是 null）。
        if (useWorkspaceStore.getState().workspace) ui.toggleZenMode()
        return
      }

      if ((event.shiftKey && key === 'F12') || (event.altKey && key === 'F7')) {
        event.preventDefault()
        event.stopPropagation()
        void findReferences()
        return
      }

      if (event.ctrlKey && key === 'Tab') {
        event.preventDefault()
        editor.cycleTab(event.shiftKey ? -1 : 1)
        return
      }

      if (event.ctrlKey && lower === 'g') {
        event.preventDefault()
        executeCommand('go-to-line')
        return
      }

      if (event.ctrlKey && !event.metaKey && event.code === 'KeyH') {
        event.preventDefault()
        if (event.altKey) executeCommand('call-hierarchy')
        else if (event.shiftKey) executeCommand('selection-history')
        else executeCommand('type-hierarchy')
        return
      }

      if (event.altKey && event.code === 'KeyZ') {
        event.preventDefault()
        executeCommand('toggle-word-wrap')
        return
      }

      if (mod && event.shiftKey && lower === 'p') {
        event.preventDefault()
        ui.openPalette('commands')
        return
      }
      if (mod && event.shiftKey && lower === 'f') {
        event.preventDefault()
        ui.openSearch()
        return
      }
      if (mod && event.shiftKey && lower === 'o') {
        event.preventDefault()
        executeCommand('document-symbols')
        return
      }
      if (mod && event.shiftKey && lower === 'c') {
        event.preventDefault()
        executeCommand('show-code')
        return
      }
      if (mod && event.shiftKey && lower === 'g') {
        event.preventDefault()
        executeCommand('show-git')
        return
      }
      if (mod && event.shiftKey && lower === 'l') {
        event.preventDefault()
        executeCommand('toggle-theme')
        return
      }
      if (mod && event.shiftKey && lower === 'w') {
        event.preventDefault()
        void getCurrentWindow().close().catch(() => undefined)
        return
      }
      if (mod && !event.shiftKey && lower === 'e') {
        event.preventDefault()
        ui.openPalette('recent')
        return
      }
      if (mod && !event.shiftKey && lower === 'p') {
        event.preventDefault()
        ui.openPalette('files')
        return
      }
      if (mod && lower === 'f') {
        event.preventDefault()
        executeCommand('find')
        return
      }
      if (mod && lower === 'o') {
        event.preventDefault()
        executeCommand('open-folder')
        return
      }
      if (mod && lower === 'w') {
        event.preventDefault()
        executeCommand('close-tab')
        return
      }
      if (mod && lower === 'b') {
        event.preventDefault()
        executeCommand('toggle-sidebar')
        return
      }
      if (mod && lower === 't') {
        event.preventDefault()
        executeCommand('workspace-symbols')
        return
      }
      if (mod && lower === 'r') {
        event.preventDefault()
        executeCommand('refresh-git')
        return
      }
      if (mod && key === '[') {
        event.preventDefault()
        editor.navigateBack()
        return
      }
      if (mod && key === ']') {
        event.preventDefault()
        editor.navigateForward()
        return
      }
      if (mod && (key === '=' || key === '+')) {
        event.preventDefault()
        executeCommand('increase-font')
        return
      }
      if (mod && key === '-') {
        event.preventDefault()
        executeCommand('decrease-font')
        return
      }
      if (mod && key === '0') {
        event.preventDefault()
        executeCommand('reset-font')
        return
      }
      if (mod && key === '/') {
        event.preventDefault()
        executeCommand('show-shortcuts')
        return
      }
      if (mod && /^[1-9]$/.test(key)) {
        event.preventDefault()
        const tab = editor.tabs[Number(key) - 1]
        if (tab) editor.activateTab(tab.id)
        return
      }
      if (key === 'Escape') {
        if (ui.searchOpen) {
          event.preventDefault()
          ui.closeSearch()
        } else if (ui.paletteOpen) {
          event.preventDefault()
          ui.closePalette()
        } else if (ui.shortcutsOpen) {
          event.preventDefault()
          ui.setShortcutsOpen(false)
        } else if (ui.workspaceMenuOpen) {
          event.preventDefault()
          ui.setWorkspaceMenuOpen(false)
        } else if (ui.contextMenu) {
          event.preventDefault()
          ui.closeContextMenu()
        } else if (ui.history.open) {
          event.preventDefault()
          ui.closeHistory()
        } else if (ui.references.open) {
          event.preventDefault()
          ui.closeReferences()
        } else if (ui.zenMode) {
          event.preventDefault()
          ui.setZenMode(false)
        }
      }
    }
    window.addEventListener('keydown', handler, true)
    return () => window.removeEventListener('keydown', handler, true)
  }, [])

  return (
    <div className={zenMode ? 'app zen' : 'app'}>
      {zenMode ? null : <TitleBar />}
      {!bootstrapped ? (
        <div className="boot-screen">
          <div className="welcome-mark" aria-hidden="true">
            <span />
          </div>
          <div className="boot-name">OnlyLook</div>
          <div className="boot-hint">正在读取工作区…</div>
        </div>
      ) : workspace ? (
        <div className="app-body">
          {zenMode ? null : <ActivityRail />}
          {mode === 'code' && sidebarOpen && !zenMode ? <Sidebar /> : null}
          <main className="main-area">
            {mode === 'code' ? (
              <CodeView />
            ) : (
              <Suspense fallback={null}>
                <GitView />
              </Suspense>
            )}
          </main>
        </div>
      ) : (
        <Welcome />
      )}
      {workspace && !zenMode ? <StatusBar /> : null}
      <CommandPalette />
      <SearchOverlay />
      <ShortcutsOverlay />
      <Toasts />
      <ContextMenu />
      {dragging ? (
        <div className="drop-overlay">
          <div className="drop-card">
            <FolderOpen size={26} strokeWidth={1.4} />
            <strong>松开以打开文件夹</strong>
            <span>松开后在这里打开</span>
          </div>
        </div>
      ) : null}
    </div>
  )
}
