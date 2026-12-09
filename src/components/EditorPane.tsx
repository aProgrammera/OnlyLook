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
import { showEditorContextMenu } from '@/lib/editorContext'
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
  // 编辑器里实际显示的模型属于哪个标签；正在加载的标签不算，所以不能用 activeTabId 代替。
  const lastModelRef = useRef<{ id: string; path: string; revision?: string } | null>(null)
  const loadToken = useRef(0)
  const blameToken = useRef(0)

  const [file, setFile] = useState<FileContent | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [binary, setBinary] = useState(false)
  const [runtime, setRuntime] = useState<MonacoRuntime | null>(null)
  // 内容被外部改写，或 .git 元数据变化（提交、切分支）后递增，让 blame 重新读取。
  const [blameNonce, setBlameNonce] = useState(0)
  const [retryNonce, setRetryNonce] = useState(0)
  const setEncoding = useEditorStore((state) => state.setEncoding)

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
      // 同名标签在新工作区里 tab id 不变，加载副作用不会因为路径相同而重跑。
      // 先把编辑器从旧模型上摘下来，再清缓存，避免显示已销毁的模型。
      editorRef.current?.setModel(null)
      lastModelRef.current = null
      loadToken.current += 1
      runtime.clearModels()
      // 视图状态按标签 id 记录，而 id 只由路径决定，新工作区的同名文件不能沿用旧工作区的滚动位置。
      viewStates.clear()
      setFile(null)
      setError(null)
      setBinary(false)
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
      const shown = lastModelRef.current
      setActiveEditor(editor, shown?.path ?? null, shown?.revision)
    })
    const resize = new ResizeObserver(() => editor.layout())
    resize.observe(container)
    const blameClicks = runtime.attachBlameClicks(editor)
    const contextMenu = editor.onContextMenu((event) => {
      showEditorContextMenu(editor, event, lastModelRef.current?.path ?? null, runtime.monaco)
    })
    return () => {
      // 切到 Git 视图会卸载编辑器，回来时要能回到原来的滚动位置。
      const shown = lastModelRef.current
      if (shown && editor.getModel()) viewStates.set(shown.id, editor.saveViewState())
      cursorListener.dispose()
      focusListener.dispose()
      blameClicks.dispose()
      contextMenu.dispose()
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
    // 以编辑器里真正显示的模型为准：快速 A→B→C 时 B 还没加载完，不能把 A 的位置记到 B 名下。
    const shown = lastModelRef.current
    if (shown && editor.getModel()) viewStates.set(shown.id, editor.saveViewState())
    const token = ++loadToken.current
    // 先记住上次光标位置：setModel 触发的 1:1 光标事件会覆盖 store 里的记录。
    const resumeAt = useEditorStore.getState().positions[tab.id] ?? null
    setLoading(true)
    setError(null)
    setBinary(false)
    setFile(null)

    void runtime.getWorkspaceModel(tab.path, {
      revision: tab.revision,
      repoRoot: tab.repoRoot,
      repoPath: tab.repoPath
    })
      .then((loaded) => {
        if (token !== loadToken.current || !editorRef.current) return
        const currentEditor = editorRef.current
        const previous = lastModelRef.current
        currentEditor.setModel(loaded.model)
        if (loaded.file?.language) runtime.highlightLanguage(loaded.file.language)
        runtime.pinModel(tab.path, tab.revision)
        // 取消 pin 的是编辑器上一个真正显示的模型，不依赖上一个标签是否还在 store 里。
        if (previous && previous.id !== tab.id) runtime.unpinModel(previous.path, previous.revision)
        lastModelRef.current = { id: tab.id, path: tab.path, revision: tab.revision }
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
        // 工作区切换作废了这次加载：重新加载当前标签，别让界面停在加载中。
        if (runtime.isModelLoadCanceled(loadError)) {
          setRetryNonce((nonce) => nonce + 1)
          return
        }
        const previous = lastModelRef.current
        if (previous) runtime.unpinModel(previous.path, previous.revision)
        lastModelRef.current = null
        // 编辑器还挂着上一个文件的模型，F12 和层级会拿旧文件的行文本去查新路径。
        editorRef.current?.setModel(null)
        setActiveEditor(editor, null)
        setError(loadError instanceof Error ? loadError.message : String(loadError))
        setLoading(false)
      })
  }, [tab?.id, tab?.path, tab?.revision, runtime, workspacePath, retryNonce])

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

  useEffect(() => {
    setEncoding(file?.encoding ?? null)
  }, [file])

  // blameNonce：文件内容被外部改写或提交、切分支之后，行标注要重取，否则会和新的行号错位。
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
    }
  }, [blameEnabled, tab?.id, tab?.path, tab?.revision, repo?.root, repoRel, runtime, blameNonce, workspacePath])

  // 切换文件或离开代码视图时清掉标注；只是重取（nonce 变化）时保留旧标注，避免闪烁。
  useEffect(() => {
    setBlameData(null, [])
  }, [tab?.id, workspacePath])
  useEffect(() => () => setBlameData(null, []), [])

  useEffect(() => {
    if (!repo) return
    const root = repo.root
    let disposed = false
    let unlisten: (() => void) | null = null
    void events
      .onGitChanged((event) => {
        if (event.roots.includes(root)) setBlameNonce((nonce) => nonce + 1)
      })
      .then((fn) => {
        if (disposed) fn()
        else unlisten = fn
      })
    return () => {
      disposed = true
      unlisten?.()
    }
  }, [repo?.root])

  useEffect(() => {
    if (!tab || !repo) return
    setLineHistoryHandler((line) => {
      void useGitStore.getState().peekHistory(tab.path, line)
    })
    return () => setLineHistoryHandler(null)
  }, [tab?.path, repo?.root, workspacePath])

  useEffect(() => {
    if (!runtime) return
    const currentRuntime = runtime
    let disposed = false
    let unlisten: (() => void) | null = null
    void events.onWorkspaceChanged((event) => {
      // 后台标签的模型失效在 App 里统一处理；活动标签在这里原地刷新。
      if (!tab || tab.revision) return
      if (!event.paths.includes(tab.path)) return
      // 整体替换内容会把光标和滚动条复位到开头，原地刷新后要回到用户刚才看的位置。
      const viewState = lastModelRef.current?.id === tab.id ? editorRef.current?.saveViewState() ?? null : null
      void currentRuntime.reloadModel(tab.path)
        .then(({ file: next, changed }) => {
          if (!changed || lastModelRef.current?.id !== tab.id) return
          if (viewState) editorRef.current?.restoreViewState(viewState)
          setFile(next)
          setBinary(next.isBinary)
          setBlameData(null, [])
          setBlameNonce((nonce) => nonce + 1)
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
            onClick={() => setRetryNonce((nonce) => nonce + 1)}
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
