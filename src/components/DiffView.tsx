import { useEffect, useRef, useState } from 'react'
import {
  AlignJustify,
  Columns2,
  ExternalLink,
  FileWarning,
  Pilcrow,
  Rows3
} from 'lucide-react'
import type { GitDiff } from '@shared/types'
import { showEditorContextMenu } from '@/lib/editorContext'
import { loadMonaco, type MonacoRuntime } from '@/lib/monaco'
import type * as monaco from 'monaco-editor'
import { FileIcon } from './FileIcon'
import { Spinner } from './Spinner'
import { useEditorStore } from '@/store/editor'
import { useGitStore } from '@/store/git'

const STATUS_COLORS: Record<string, string> = {
  A: 'var(--green)',
  M: 'var(--yellow)',
  D: 'var(--red)',
  R: 'var(--blue-strong)',
  C: 'var(--blue-strong)',
  U: 'var(--teal)',
  '!': 'var(--red-strong)',
  T: 'var(--purple)'
}

export function DiffView({
  diff,
  loading,
  onOpen,
  openLabel
}: {
  diff: GitDiff | null
  loading: boolean
  onOpen?: () => void
  openLabel?: string
}) {
  const containerRef = useRef<HTMLDivElement>(null)
  const editorRef = useRef<monaco.editor.IStandaloneDiffEditor | null>(null)
  const modelsRef = useRef<[monaco.editor.ITextModel, monaco.editor.ITextModel] | null>(null)
  // 当前模型对应的内容；状态刷新重新拉到同样的 diff 时据此跳过模型替换。
  const shownRef = useRef<{ key: string; old: string; new: string; language: string } | null>(null)
  const diffMode = useGitStore((state) => state.diffMode)
  const ignoreWhitespace = useGitStore((state) => state.ignoreWhitespace)
  const setDiffMode = useGitStore((state) => state.setDiffMode)
  const setIgnoreWhitespace = useGitStore((state) => state.setIgnoreWhitespace)
  const fontSize = useEditorStore((state) => state.fontSize)
  const wordWrap = useEditorStore((state) => state.wordWrap)
  const [runtime, setRuntime] = useState<MonacoRuntime | null>(null)

  useEffect(() => {
    let disposed = false
    void loadMonaco().then((next) => {
      if (!disposed) setRuntime(next)
    })
    return () => {
      disposed = true
    }
  }, [])

  useEffect(() => {
    const container = containerRef.current
    if (!container || !runtime) return
    const editor = runtime.monaco.editor.createDiffEditor(
      container,
      runtime.diffOptions(diffMode, ignoreWhitespace, fontSize, wordWrap)
    )
    editorRef.current = editor
    const menus = [editor.getOriginalEditor(), editor.getModifiedEditor()].map((pane) =>
      pane.onContextMenu((event) => showEditorContextMenu(pane, event, null, runtime.monaco))
    )
    const resize = new ResizeObserver(() => editor.layout())
    resize.observe(container)
    return () => {
      menus.forEach((menu) => menu.dispose())
      resize.disconnect()
      editor.dispose()
      editorRef.current = null
      modelsRef.current?.forEach((model) => model.dispose())
      modelsRef.current = null
      shownRef.current = null
    }
  }, [runtime])

  useEffect(() => {
    editorRef.current?.updateOptions({
      renderSideBySide: diffMode === 'split',
      ignoreTrimWhitespace: ignoreWhitespace,
      fontSize,
      lineHeight: Math.round(fontSize * 1.62),
      diffWordWrap: wordWrap ? 'on' : 'off'
    })
  }, [diffMode, ignoreWhitespace, fontSize, wordWrap])

  useEffect(() => {
    const editor = editorRef.current
    if (!editor || !runtime) return
    if (!diff || diff.binary) {
      editor.setModel(null)
      modelsRef.current?.forEach((model) => model.dispose())
      modelsRef.current = null
      shownRef.current = null
      return
    }
    const key = `${diff.mode}:${diff.revision ?? ''}:${diff.path}`
    const shown = shownRef.current
    if (
      shown &&
      shown.key === key &&
      shown.language === diff.language &&
      shown.old === diff.oldContent &&
      shown.new === diff.newContent
    ) {
      return
    }
    // 同一个文件的内容变了：替换模型后回到刚才的滚动位置，不然每次外部保存都会跳回顶部。
    const panes = [editor.getOriginalEditor(), editor.getModifiedEditor()]
    const scroll =
      shown?.key === key
        ? panes.map((pane) => ({ top: pane.getScrollTop(), left: pane.getScrollLeft() }))
        : null
    runtime.highlightLanguage(diff.language)
    const suffix = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`
    const original = runtime.monaco.editor.createModel(
      diff.oldContent,
      diff.language,
      runtime.monaco.Uri.parse(`inmemory://glance/original-${suffix}`)
    )
    const modified = runtime.monaco.editor.createModel(
      diff.newContent,
      diff.language,
      runtime.monaco.Uri.parse(`inmemory://glance/modified-${suffix}`)
    )
    const previous = modelsRef.current
    modelsRef.current = [original, modified]
    editor.setModel({ original, modified })
    previous?.forEach((model) => model.dispose())
    shownRef.current = { key, old: diff.oldContent, new: diff.newContent, language: diff.language }
    scroll?.forEach((position, index) => {
      panes[index].setScrollPosition({ scrollTop: position.top, scrollLeft: position.left })
    })
  }, [diff, runtime])

  const statusColor = diff ? STATUS_COLORS[diff.status] ?? 'var(--text-2)' : 'var(--text-2)'

  return (
    <div className="diff-view">
      <div className="diff-toolbar">
        <div className="diff-title">
          <FileIcon name={diff?.path ?? ''} size={13} />
          <span className="diff-path">{diff?.path ?? '差异'}</span>
          {diff?.origPath ? <span className="diff-orig">← {diff.origPath}</span> : null}
          {diff ? (
            <span className="diff-status" style={{ color: statusColor }}>
              {diff.status}
            </span>
          ) : null}
        </div>
        <div className="diff-actions">
          {diff ? (
            <span className="diff-stats">
              <span className="diff-add">+{diff.additions}</span>
              <span className="diff-del">−{diff.deletions}</span>
            </span>
          ) : null}
          <button
            className={`icon-button small ${diffMode === 'split' ? 'active' : ''}`}
            title="并排显示"
            aria-label="并排显示"
            onClick={() => setDiffMode('split')}
          >
            <Columns2 size={13} />
          </button>
          <button
            className={`icon-button small ${diffMode === 'inline' ? 'active' : ''}`}
            title="内联显示"
            aria-label="内联显示"
            onClick={() => setDiffMode('inline')}
          >
            <AlignJustify size={13} />
          </button>
          <button
            className={`icon-button small ${ignoreWhitespace ? 'active' : ''}`}
            title="忽略空白差异"
            aria-label="忽略空白差异"
            onClick={() => setIgnoreWhitespace(!ignoreWhitespace)}
          >
            <Pilcrow size={13} />
          </button>
          {onOpen ? (
            <button className="diff-open" onClick={onOpen}>
              <ExternalLink size={12} />
              {openLabel ?? '打开'}
            </button>
          ) : null}
        </div>
      </div>

      <div className="diff-body">
        <div ref={containerRef} className="diff-editor" />
        {loading ? (
          <div className="diff-state">
            <Spinner size={18} />
            <span>正在读取差异…</span>
          </div>
        ) : null}
        {!loading && !diff ? (
          <div className="diff-state">
            <Rows3 size={22} strokeWidth={1.4} />
            <span>选择文件查看差异</span>
          </div>
        ) : null}
        {!loading && diff?.binary ? (
          <div className="diff-state">
            <FileWarning size={24} />
            <span>二进制文件，无法显示文本差异</span>
          </div>
        ) : null}
        {diff?.truncated && !diff.binary ? (
          <div className="editor-banner">
            <FileWarning size={13} />
            文件较大，差异内容已截断
          </div>
        ) : null}
      </div>
    </div>
  )
}
