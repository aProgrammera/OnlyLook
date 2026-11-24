import { useEffect, useMemo, useRef, useState } from 'react'
import { AlertCircle, FileWarning, RotateCw } from 'lucide-react'
import type { FileContent } from '@shared/types'
import { api, events } from '@/lib/api'
import { loadMonaco, type MonacoRuntime } from '@/lib/monaco'
import type * as monaco from 'monaco-editor'
import {
  setBlameData,
  setLineHistoryHandler
} from '@/lib/blame'
import { setActiveEditor } from '@/lib/editorBridge'
import { formatBytes } from '@/lib/format'
import { revealLabel } from '@/lib/platform'
import { repoFilePath, repoForFile } from '@/lib/path'
import { FileIcon } from './FileIcon'
import { Spinner } from './Spinner'
import { useEditorStore, type Tab } from '@/store/editor'
import { useGitStore } from '@/store/git'
import { useWorkspaceStore } from '@/store/workspace'

const viewStates = new Map<string, monaco.editor.ICodeEditorViewState | null>()
let lastWorkspacePath: string | null = null

function placeReveal(
  editor: monaco.editor.IStandaloneCodeEditor,
  monacoApi: MonacoRuntime['monaco'],
  reveal: { line: number; column: number; endLine?: number; endColumn?: number }
): void {
  if (reveal.endLine && reveal.endColumn) {
    editor.setSelection(
      new monacoApi.Selection(reveal.line, reveal.column, reveal.endLine, reveal.endColumn)
    )
  } else {
    editor.setPosition({ lineNumber: reveal.line, column: reveal.column })
  }
  editor.revealLineInCenterIfOutsideViewport(reveal.line)
  editor.focus()
}

export function EditorPane() {
  const tabs = useEditorStore((state) => state.tabs)
  const activeTabId = useEditorStore((state) => state.activeTabId)
  const fontSize = useEditorStore((state) => state.fontSize)
  const wordWrap = useEditorStore((state) => state.wordWrap)
  const minimap = useEditorStore((state) => state.minimap)
  const blameEnabled = useEditorStore((state) => state.blameEnabled)
  const reveal = useEditorStore((state) => state.reveal)
  const setCursor = useEditorStore((state) => state.setCursor)
  const repos = useWorkspaceStore((state) => state.repos)
  const workspacePath = useWorkspaceStore((state) => state.workspace?.path)

  const tab = tabs.find((item) => item.id === activeTabId) as Tab | undefined
  const containerRef = useRef<HTMLDivElement>(null)
  const editorRef = useRef<monaco.editor.IStandaloneCodeEditor | null>(null)
  const currentTabRef = useRef<string | null>(null)
  const lastModelRef = useRef<{ path: string; revision?: string } | null>(null)
  const loadToken = useRef(0)
  const blameToken = useRef(0)

  const [file, setFile] = useState<FileContent | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [binary, setBinary] = useState(false)
  const [runtime, setRuntime] = useState<MonacoRuntime | null>(null)
  const [reloadNonce, setReloadNonce] = useState(0)

  const repo = useMemo(() => (tab ? repoForFile(repos, tab.path) : null), [repos, tab?.path])
  const repoRel = useMemo(() => (tab && repo ? repoFilePath(repo, tab.path) : null), [repo, tab?.path])

  useEffect(() => {
    let disposed = false
    void loadMonaco().then((next) => {
      if (!disposed) setRuntime(next)
    })
    return () => {
      disposed = true
    }
  }, [])

  // 工作区切换时丢弃全部模型，旧仓库的内容不能出现在新工作区的同名路径下。
  useEffect(() => {
    if (!runtime) return
    if (lastWorkspacePath !== null && lastWorkspacePath !== workspacePath) {
      runtime.clearModels()
      // 视图状态按标签 id 记录，而 id 只由路径决定，新工作区的同名文件不能沿用旧工作区的滚动位置。
      viewStates.clear()
    }
    lastWorkspacePath = workspacePath ?? null
  }, [workspacePath, runtime])

  useEffect(() => {
    const container = containerRef.current
    if (!container || !runtime) return
    const editor = runtime.monaco.editor.create(
      container,
      runtime.editorOptions(fontSize, wordWrap, minimap)
    )
    editorRef.current = editor
    const cursorListener = editor.onDidChangeCursorPosition((event) => {
      setCursor(event.position.lineNumber, event.position.column)
    })
    const focusListener = editor.onDidFocusEditorText(() => {
      const state = useEditorStore.getState()
      const active = state.tabs.find((item) => item.id === state.activeTabId)
      setActiveEditor(editor, active?.path ?? null, active?.revision)
    })
    const resize = new ResizeObserver(() => editor.layout())
    resize.observe(container)
    const blameClicks = runtime.attachBlameClicks(editor)
    return () => {
      cursorListener.dispose()
      focusListener.dispose()
      blameClicks.dispose()
      resize.disconnect()
      editor.dispose()
      editorRef.current = null
      setActiveEditor(null, null)
    }
  }, [runtime])

  useEffect(() => {
    editorRef.current?.updateOptions({
      fontSize,
      lineHeight: Math.round(fontSize * 1.62),
      wordWrap: wordWrap ? 'on' : 'off',
      minimap: { enabled: minimap }
    })
  }, [fontSize, wordWrap, minimap])

  useEffect(() => {
    if (!runtime) return
    const editor = editorRef.current
    if (!editor || !tab) {
      setLoading(false)
      return
    }
    const previous = currentTabRef.current
    if (previous && editor.getModel()) {
      viewStates.set(previous, editor.saveViewState())
      const previousTab = useEditorStore.getState().tabs.find((item) => item.id === previous)
      if (previousTab) runtime.unpinModel(previousTab.path, previousTab.revision)
    }
    currentTabRef.current = tab.id
    const token = ++loadToken.current
    // 先记住上次光标位置：setModel 触发的 1:1 光标事件会覆盖 store 里的记录。
    const resumeAt = useEditorStore.getState().positions[tab.id] ?? null
    setLoading(true)
    setError(null)
    setBinary(false)
    setFile(null)
    setActiveEditor(editor, tab.path, tab.revision)

    void runtime.getWorkspaceModel(tab.path, {
      revision: tab.revision,
      repoRoot: tab.repoRoot,
      repoPath: tab.repoPath
    })
      .then((loaded) => {
        if (token !== loadToken.current || !editorRef.current) return
        const currentEditor = editorRef.current
        currentEditor.setModel(loaded.model)
        if (loaded.file?.language) runtime.highlightLanguage(loaded.file.language)
        runtime.pinModel(tab.path, tab.revision)
        lastModelRef.current = { path: tab.path, revision: tab.revision }
        setFile(loaded.file)
        setBinary(Boolean(loaded.file?.isBinary))
        setLoading(false)
        const pending = useEditorStore.getState().reveal
        const saved = viewStates.get(tab.id)
        if (pending && pending.tabId === tab.id) {
          placeReveal(currentEditor, runtime.monaco, pending)
          useEditorStore.getState().clearReveal()
        } else if (saved) {
          currentEditor.restoreViewState(saved)
        } else if (resumeAt) {
          const position = { lineNumber: resumeAt.line, column: resumeAt.column }
          currentEditor.setPosition(position)
          currentEditor.revealPositionInCenterIfOutsideViewport(position)
        } else {
          currentEditor.revealLine(1)
        }
        currentEditor.focus()
        setActiveEditor(currentEditor, tab.path, tab.revision)
        if (loaded.file && !loaded.file.isBinary) {
          const position = currentEditor.getPosition()
          if (position) setCursor(position.lineNumber, position.column)
        }
      })
      .catch((loadError) => {
        if (token !== loadToken.current) return
        setError(loadError instanceof Error ? loadError.message : String(loadError))
        setLoading(false)
      })
  }, [tab?.id, tab?.path, tab?.revision, runtime])

  useEffect(() => {
    return () => {
      if (lastModelRef.current) {
        runtime?.unpinModel(lastModelRef.current.path, lastModelRef.current.revision)
        lastModelRef.current = null
      }
    }
  }, [runtime])

  useEffect(() => {
    const editor = editorRef.current
    if (!editor || !runtime || !reveal || !tab || reveal.tabId !== tab.id) return
    const shown = lastModelRef.current
    // 模型还是上一个文件时先别消费，等这次加载完成再定位。
    if (!shown || shown.path !== tab.path || shown.revision !== tab.revision) return
    placeReveal(editor, runtime.monaco, reveal)
    useEditorStore.getState().clearReveal()
  }, [reveal?.nonce, tab?.id, tab?.path, tab?.revision, runtime])

  // reloadNonce：文件在外部被改写后内容已刷新，行标注要跟着重取，否则会和新的行号错位。
  useEffect(() => {
    if (!runtime) return
    const token = ++blameToken.current
    if (!blameEnabled || !tab || tab.revision || !repo || !repoRel) {
      setBlameData(null, [])
      return
    }
    let canceled = false
    void api.git
      .blame(repo.root, repoRel)
      .then((lines) => {
        if (canceled || token !== blameToken.current) return
        setBlameData(tab.path, lines)
      })
      .catch(() => {
        if (canceled || token !== blameToken.current) return
        setBlameData(null, [])
      })
    return () => {
      canceled = true
      if (token === blameToken.current) setBlameData(null, [])
    }
  }, [blameEnabled, tab?.id, tab?.path, tab?.revision, repo?.root, repoRel, runtime, reloadNonce])

  useEffect(() => {
    if (!tab || !repo) return
    setLineHistoryHandler((line) => {
      void useGitStore.getState().peekHistory(tab.path, line)
    })
    return () => setLineHistoryHandler(null)
  }, [tab?.path, repo?.root])

  useEffect(() => {
    if (!runtime) return
    const currentRuntime = runtime
    let disposed = false
    let unlisten: (() => void) | null = null
    void events.onWorkspaceChanged((event) => {
      // 后台标签的模型直接失效，切回时重新读盘；活动标签下面原地刷新。
      currentRuntime.invalidateModels(event.paths)
      if (!tab || tab.revision) return
      if (!event.paths.includes(tab.path)) return
      // 整体替换内容会把光标和滚动条复位到开头，原地刷新后要回到用户刚才看的位置。
      const viewState = editorRef.current?.saveViewState() ?? null
      void currentRuntime.reloadModel(tab.path)
        .then((next) => {
          if (!next || currentTabRef.current !== tab.id) return
          if (viewState) editorRef.current?.restoreViewState(viewState)
          setFile(next)
          setBinary(next.isBinary)
          setReloadNonce((nonce) => nonce + 1)
        })
        .catch(() => {
          // Keep the last readable content when a file disappears mid-read.
        })
    }).then((fn) => {
      if (disposed) fn()
      else unlisten = fn
    })
    return () => {
      disposed = true
      unlisten?.()
    }
  }, [tab?.id, tab?.path, tab?.revision, runtime])

  if (!tab) return null

  return (
    <div className="editor-pane">
      <div ref={containerRef} className="monaco-host" />
      {loading ? (
        <div className="editor-state">
          <Spinner size={18} />
          <span>正在打开 {tab.title}</span>
        </div>
      ) : null}
      {!loading && binary ? (
        <div className="editor-state binary-state">
          <FileIcon name={tab.path} size={34} />
          <h3>{tab.title}</h3>
          <p>二进制文件，无法以文本方式预览。</p>
          {file ? <span className="dim">{formatBytes(file.size)}</span> : null}
          <button className="secondary-button" onClick={() => void api.workspace.reveal(tab.path)}>
            {revealLabel}
          </button>
        </div>
      ) : null}
      {!loading && error ? (
        <div className="editor-state error-state">
          <AlertCircle size={24} />
          <h3>无法打开文件</h3>
          <p>{error}</p>
          <button
            className="secondary-button"
            onClick={() => {
              setError(null)
              const editor = editorRef.current
              if (editor && tab && runtime) {
                setLoading(true)
                void runtime.getWorkspaceModel(tab.path, {
                  revision: tab.revision,
                  repoRoot: tab.repoRoot,
                  repoPath: tab.repoPath
                })
                  .then((loaded) => {
                    if (currentTabRef.current !== tab.id) return
                    editor.setModel(loaded.model)
                    // 不 pin 的话，这个正在显示的模型会在下次外部修改时被当作后台缓存释放掉。
                    runtime.pinModel(tab.path, tab.revision)
                    lastModelRef.current = { path: tab.path, revision: tab.revision }
                    setFile(loaded.file)
                    setBinary(Boolean(loaded.file?.isBinary))
                    setLoading(false)
                  })
                  .catch((retryError) => {
                    if (currentTabRef.current !== tab.id) return
                    setError(retryError instanceof Error ? retryError.message : String(retryError))
                    setLoading(false)
                  })
              }
            }}
          >
            <RotateCw size={13} />
            重试
          </button>
        </div>
      ) : null}
      {!loading && file?.truncated ? (
        <div className="editor-banner">
          <FileWarning size={13} />
          文件较大，仅显示前 4 MB
        </div>
      ) : null}
    </div>
  )
}
