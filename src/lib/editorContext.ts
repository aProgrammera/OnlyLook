import type * as monaco from 'monaco-editor'
import type { MonacoRuntime } from './monaco'
import { useUiStore } from '@/store/ui'
import { editorMenuItems } from './editorMenu'

type MonacoApi = MonacoRuntime['monaco']

export function showEditorContextMenu(
  editor: monaco.editor.ICodeEditor,
  event: monaco.editor.IEditorMouseEvent,
  filePath: string | null,
  api: MonacoApi
): void {
  const kind = event.target.type
  if (kind === api.editor.MouseTargetType.OVERLAY_WIDGET) return
  event.event.preventDefault()
  event.event.stopPropagation()
  const textTargets = new Set<monaco.editor.MouseTargetType>([
    api.editor.MouseTargetType.CONTENT_TEXT,
    api.editor.MouseTargetType.CONTENT_EMPTY,
    api.editor.MouseTargetType.TEXTAREA
  ])
  if (!textTargets.has(kind)) return

  const position = event.target.position
  const selection = editor.getSelection()
  if (position && (!selection || !selection.containsPosition(position))) {
    editor.setPosition(position)
  }
  const current = editor.getSelection()
  const model = editor.getModel()
  const selectedText = current && model && !current.isEmpty() ? model.getValueInRange(current) : ''
  const browser = event.event.browserEvent
  if (!(browser instanceof MouseEvent)) return
  const items = editorMenuItems(selectedText, filePath)
  if (!items.length) return
  useUiStore.getState().openContextMenu(browser.clientX, browser.clientY, items)
}
