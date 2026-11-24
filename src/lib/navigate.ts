import type { SearchMatch, SymbolLocation } from '@shared/types'
import { api } from './api'
import { editorFile, getEditorContext, selectionLines, triggerEditorAction } from './editorBridge'
import { useUiStore } from '@/store/ui'
import { useGitStore } from '@/store/git'

function requestFrom(context: NonNullable<ReturnType<typeof getEditorContext>>) {
  return {
    file: context.path,
    line: context.line,
    column: context.column,
    word: context.word,
    lineText: context.lineText,
    receiver: context.receiver
  }
}

function place(node: SymbolLocation): SearchMatch {
  const label = node.container ? `${node.container} · ${node.preview}` : node.preview
  return {
    file: node.file,
    line: node.line,
    column: node.column,
    endColumn: node.column,
    text: `${label} · ${node.file}`,
    textOffset: 0,
    matchText: ''
  }
}

function cursorContext() {
  const ui = useUiStore.getState()
  const context = getEditorContext()
  if (!context) {
    ui.showToast('请先把光标放到一个符号上', 'info')
    return null
  }
  if (context.revision) {
    ui.showToast('历史版本不能跳转', 'error')
    return null
  }
  return context
}

export function goToDefinition(): void {
  if (!cursorContext()) return
  triggerEditorAction('editor.action.revealDefinition')
}

export async function showTypeHierarchy(): Promise<void> {
  const context = cursorContext()
  if (!context) return
  const ui = useUiStore.getState()
  try {
    const result = await api.symbols.typeHierarchy(requestFrom(context))
    const groups = [
      { heading: '父类型', matches: result.supers.map(place) },
      { heading: '子类型', matches: result.subs.map(place) }
    ].filter((group) => group.matches.length > 0)
    if (!groups.length) {
      ui.showToast('没有找到类型上下级', 'info')
      return
    }
    ui.setMode('code')
    ui.openHierarchy(result.name, groups)
  } catch (error) {
    ui.showToast(error instanceof Error ? error.message : String(error), 'error')
  }
}

export async function showCallHierarchy(): Promise<void> {
  const context = cursorContext()
  if (!context) return
  const ui = useUiStore.getState()
  try {
    const result = await api.symbols.callHierarchy(requestFrom(context))
    const groups = [
      { heading: '谁调用了它', matches: result.callers.map(place) },
      { heading: '它调用了谁', matches: result.callees.map(place) }
    ].filter((group) => group.matches.length > 0)
    if (!groups.length) {
      ui.showToast('没有找到调用上下级', 'info')
      return
    }
    ui.setMode('code')
    ui.openHierarchy(result.name, groups)
  } catch (error) {
    ui.showToast(error instanceof Error ? error.message : String(error), 'error')
  }
}

export function showSelectionHistory(): void {
  const ui = useUiStore.getState()
  const file = editorFile()
  if (!file) {
    ui.showToast('请先打开一个文件', 'info')
    return
  }
  if (file.revision) {
    ui.showToast('历史版本不能查看这段历史', 'error')
    return
  }
  const range = selectionLines()
  void useGitStore.getState().peekHistory(file.path, range?.start ?? file.line, range?.end)
}

export async function findReferences(): Promise<void> {
  const ui = useUiStore.getState()
  const context = cursorContext()
  if (!context) return
  try {
    const result = await api.symbols.references({
      file: context.path,
      line: context.line,
      column: context.column,
      word: context.word,
      lineText: context.lineText,
      receiver: context.receiver
    })
    ui.openReferences(result.word, result.matches, result.truncated)
    if (!result.matches.length) ui.showToast('没有找到引用', 'info')
  } catch (error) {
    ui.showToast(error instanceof Error ? error.message : String(error), 'error')
  }
}
