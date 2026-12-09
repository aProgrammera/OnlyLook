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
  const bounds = wordBounds(lineText, position.column)
  const word = lineText.slice(bounds.start, bounds.end)
  if (!word) return null
  return {
    path: activePath,
    revision: activeRevision,
    line: position.lineNumber,
    column: position.column,
    word,
    lineText,
    // 接收者要从词首往前找；光标落在词中间时从光标处往前找会把它漏掉。
    receiver: receiverBefore(lineText, bounds.start + 1)
  }
}

// 后端按 Unicode 判定标识符字符，这里必须一致，否则中文标识符的 hover 和跳转会取到空词。
const WORD_CHAR = /[\p{L}\p{N}_$]/u

/** 以 index 结尾的单词字符占几个 UTF-16 单元；不是单词字符返回 0。 */
function wordUnitsBefore(text: string, index: number): number {
  if (index <= 0) return 0
  const low = text.charCodeAt(index - 1)
  if (index >= 2 && low >= 0xdc00 && low <= 0xdfff) {
    const high = text.charCodeAt(index - 2)
    if (high >= 0xd800 && high <= 0xdbff) return WORD_CHAR.test(text.slice(index - 2, index)) ? 2 : 0
  }
  return WORD_CHAR.test(text[index - 1]) ? 1 : 0
}

function wordUnitsAt(text: string, index: number): number {
  const code = text.codePointAt(index)
  if (code === undefined) return 0
  const units = code > 0xffff ? 2 : 1
  return WORD_CHAR.test(text.slice(index, index + units)) ? units : 0
}

/** 光标所在单词的范围（0 基 UTF-16 下标，end 不含）。column 是 Monaco 的 1 基列号；光标紧贴在词尾时也算在词内。 */
export function wordBounds(lineText: string, column: number): { start: number; end: number } {
  const index = Math.max(0, Math.min(lineText.length, column - 1))
  let start = index
  for (let units = wordUnitsBefore(lineText, start); units; units = wordUnitsBefore(lineText, start)) {
    start -= units
  }
  let end = index
  for (let units = wordUnitsAt(lineText, end); units; units = wordUnitsAt(lineText, end)) end += units
  return { start, end }
}

export function extractWord(lineText: string, column: number): string {
  const { start, end } = wordBounds(lineText, column)
  return lineText.slice(start, end)
}

/** 光标前面紧挨着的 `接收者.`，用于区分同名成员。 */
export function receiverBefore(lineText: string, column: number): string | undefined {
  const before = lineText.slice(0, Math.max(0, column - 1))
  return before.match(/([\p{L}_$][\p{L}\p{N}_$]*)\s*\.\s*$/u)?.[1]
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

