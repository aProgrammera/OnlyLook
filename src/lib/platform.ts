export const isMac = /Mac|iPhone|iPad/.test(navigator.platform) || navigator.userAgent.includes('Mac')

export const revealLabel = isMac ? '在 Finder 中显示' : '在资源管理器中显示'

/** 快捷键文案：Mac 用 ⌘，Windows 用 Ctrl。按键行为在 App 里用同一套判断。 */
export function formatShortcut(shortcut: string): string {
  if (isMac) return shortcut
  return shortcut
    .replaceAll('⌘', 'Ctrl+')
    .replaceAll('⇧', 'Shift+')
    .replaceAll('⌥', 'Alt+')
    .replaceAll('⌃', 'Ctrl+')
    .replace(/\+$/, '')
}
