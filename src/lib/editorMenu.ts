import type { ContextMenuItem } from '@/store/ui'
import { executeCommand } from './executeCommand'
import { formatShortcut, revealLabel } from './platform'

/** 代码上的右键菜单。不用编辑器自带的英文菜单，快捷键也不会被拆成单独一行。 */
export function editorMenuItems(selectedText: string, filePath: string | null): ContextMenuItem[] {
  const items: ContextMenuItem[] = []
  if (filePath) {
    items.push(
      { label: '转到定义', shortcut: formatShortcut('F12'), action: () => executeCommand('goto-definition') },
      { label: '查找引用', shortcut: formatShortcut('⇧F12'), action: () => executeCommand('find-references') },
      { label: '类型上下级', shortcut: formatShortcut('⌃H'), action: () => executeCommand('type-hierarchy') },
      { label: '调用上下级', shortcut: formatShortcut('⌃⌥H'), action: () => executeCommand('call-hierarchy') },
      { separator: true }
    )
  }
  if (selectedText) {
    items.push({
      label: '复制',
      shortcut: formatShortcut('⌘C'),
      action: () => {
        void navigator.clipboard.writeText(selectedText)
      }
    })
  }
  if (filePath) {
    items.push(
      { label: '选区历史', shortcut: formatShortcut('⌃⇧H'), action: () => executeCommand('selection-history') },
      { separator: true },
      { label: '复制相对路径', action: () => executeCommand('copy-path') },
      { label: revealLabel, action: () => executeCommand('reveal') }
    )
  }
  return items
}
