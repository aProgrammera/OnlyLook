import type * as monaco from 'monaco-editor'

export type OpenLocationHandler = (
  path: string,
  line: number,
  column: number,
  endLine?: number,
  endColumn?: number
) => void

let openLocationHandler: OpenLocationHandler | null = null
let activeEditor: monaco.editor.IStandaloneCodeEditor | null = null
let activePath: string | null = null
let activeRevision: string | undefined

export function setOpenLocationHandler(handler: OpenLocationHandler | null): void {
  openLocationHandler = handler
}

export function getOpenLocationHandler(): OpenLocationHandler | null {
  return openLocationHandler
}

export function setActiveEditor(
  editor: monaco.editor.IStandaloneCodeEditor | null,
  path: string | null,
  revision?: string
): void {
  activeEditor = editor
  activePath = path
  activeRevision = revision
}

export interface EditorContext {
  path: string
  revision?: string
  line: number
  column: number
  word: string
  lineText: string
  receiver?: string
}

export function getEditorContext(): EditorContext | null {
  if (!activeEditor || !activePath) return null
  const position = activeEditor.getPosition()
  if (!position) return null
  const model = activeEditor.getModel()
  if (!model) return null
  const lineText = model.getLineContent(position.lineNumber)
  const word = extractWord(lineText, position.column)
  if (!word) return null
  const before = lineText.slice(0, Math.max(0, position.column - 1))
  const receiverMatch = before.match(/([A-Za-z_$][\w$]*)\s*\.\s*$/)
  return {
    path: activePath,
    revision: activeRevision,
    line: position.lineNumber,
    column: position.column,
    word,
    lineText,
    receiver: receiverMatch?.[1]
  }
}

export function extractWord(lineText: string, column: number): string {
  const index = Math.max(0, Math.min(lineText.length, column - 1))
  let start = index
  while (start > 0 && /[\w$]/.test(lineText[start - 1])) start--
  let end = index
  while (end < lineText.length && /[\w$]/.test(lineText[end])) end++
  if (start === end && start > 0 && /[\w$]/.test(lineText[start - 1])) start--
  return lineText.slice(start, end)
}

export function editorFile(): { path: string; revision?: string; line: number } | null {
  if (!activeEditor || !activePath) return null
  const position = activeEditor.getPosition()
  if (!position) return null
  return { path: activePath, revision: activeRevision, line: position.lineNumber }
}

export function selectionLines(): { start: number; end: number } | null {
  const selection = activeEditor?.getSelection()
  if (!selection || selection.isEmpty()) return null
  const start = Math.min(selection.startLineNumber, selection.endLineNumber)
  const end = Math.max(selection.startLineNumber, selection.endLineNumber)
  if (start === end) return null
  return { start, end }
}

export function triggerEditorAction(actionId: string): void {
  if (!activeEditor) return
  activeEditor.focus()
  void activeEditor.getAction(actionId)?.run()
}

