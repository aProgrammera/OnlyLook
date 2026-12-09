import type { CommandDescriptor } from '@shared/types'
import { isMac, revealLabel } from './platform'

export const COMMANDS: CommandDescriptor[] = [
  {
    id: 'open-folder',
    title: '打开文件夹',
    category: '文件',
    shortcut: '⌘O',
    keywords: 'open folder workspace',
    when: 'always'
  },
  {
    id: 'quick-open',
    title: '快速打开文件',
    category: '导航',
    shortcut: '⌘P',
    keywords: 'quick open file goto recent',
    when: 'workspace'
  },
  {
    id: 'recent-files',
    title: '最近文件',
    category: '导航',
    shortcut: '⌘E',
    keywords: 'recent files history',
    when: 'workspace'
  },
  {
    id: 'goto-definition',
    title: '转到定义',
    category: '导航',
    shortcut: 'F12',
    keywords: 'definition declaration goto',
    when: 'file'
  },
  {
    id: 'find-references',
    title: '查找引用',
    category: '导航',
    shortcut: '⇧F12',
    keywords: 'references usages find',
    when: 'file'
  },
  {
    id: 'type-hierarchy',
    title: '类型上下级',
    category: '导航',
    shortcut: '⌃H',
    keywords: 'type hierarchy extends implements',
    when: 'file'
  },
  {
    id: 'call-hierarchy',
    title: '调用上下级',
    category: '导航',
    shortcut: '⌃⌥H',
    keywords: 'call hierarchy callers callees',
    when: 'file'
  },
  {
    id: 'find-in-files',
    title: '在文件夹中查找',
    category: '搜索',
    shortcut: '⌘⇧F',
    keywords: 'search grep find text',
    when: 'workspace'
  },
  {
    id: 'document-symbols',
    title: '转到文件内符号',
    category: '导航',
    shortcut: '⌘⇧O',
    keywords: 'symbol outline class method',
    when: 'file'
  },
  {
    id: 'workspace-symbols',
    title: '转到工作区符号',
    category: '导航',
    shortcut: '⌘T',
    keywords: 'workspace symbol class method',
    when: 'workspace'
  },
  {
    id: 'go-to-line',
    title: '转到行',
    category: '导航',
    shortcut: '⌃G',
    keywords: 'line goto',
    when: 'file'
  },
  {
    id: 'find',
    title: '在文件内查找',
    category: '搜索',
    shortcut: '⌘F',
    keywords: 'find in file',
    when: 'file'
  },
  {
    id: 'copy-path',
    title: '复制当前文件路径',
    category: '文件',
    keywords: 'copy path',
    when: 'file'
  },
  {
    id: 'copy-absolute-path',
    title: '复制当前文件绝对路径',
    category: '文件',
    keywords: 'copy absolute full path',
    when: 'file'
  },
  {
    id: 'reveal',
    title: revealLabel,
    category: '文件',
    keywords: 'reveal finder',
    when: 'file'
  },
  {
    id: 'back',
    title: '后退',
    category: '导航',
    shortcut: '⌘[',
    keywords: 'back history',
    when: 'always'
  },
  {
    id: 'forward',
    title: '前进',
    category: '导航',
    shortcut: '⌘]',
    keywords: 'forward history',
    when: 'always'
  },
  {
    id: 'toggle-sidebar',
    title: '显示 / 隐藏侧栏',
    category: '视图',
    shortcut: '⌘B',
    keywords: 'sidebar panel',
    when: 'always'
  },
  {
    id: 'toggle-word-wrap',
    title: '自动换行',
    category: '视图',
    shortcut: '⌥Z',
    keywords: 'word wrap',
    when: 'always'
  },
  {
    id: 'toggle-minimap',
    title: '代码缩略图',
    category: '视图',
    keywords: 'minimap',
    when: 'always'
  },
  {
    id: 'toggle-blame',
    title: '显示 / 隐藏 Git Blame',
    category: 'Git',
    keywords: 'blame annotate author',
    when: 'file'
  },
  {
    id: 'increase-font',
    title: '增大字号',
    category: '视图',
    shortcut: '⌘=',
    keywords: 'zoom font bigger',
    when: 'always'
  },
  {
    id: 'decrease-font',
    title: '减小字号',
    category: '视图',
    shortcut: '⌘-',
    keywords: 'zoom font smaller',
    when: 'always'
  },
  {
    id: 'reset-font',
    title: '重置字号',
    category: '视图',
    shortcut: '⌘0',
    keywords: 'zoom font reset',
    when: 'always'
  },
  {
    id: 'toggle-zen',
    title: '专注模式',
    category: '视图',
    shortcut: isMac ? '⌥⌘F' : 'Ctrl+Shift+F11',
    keywords: 'zen focus distraction free fullscreen 禅模式 专注 全屏',
    when: 'workspace'
  },
  {
    id: 'show-shortcuts',
    title: '键盘快捷键',
    category: '帮助',
    shortcut: '⌘/',
    keywords: 'keyboard shortcuts help',
    when: 'always'
  },
  {
    id: 'show-git',
    title: '打开 Git 视图',
    category: 'Git',
    shortcut: '⌘⇧G',
    keywords: 'git history source control',
    when: 'workspace'
  },
  {
    id: 'show-code',
    title: '打开代码视图',
    category: '视图',
    shortcut: '⌘⇧C',
    keywords: 'code reader files',
    when: 'always'
  },
  {
    id: 'toggle-theme',
    title: '切换日间 / 夜间主题',
    category: '视图',
    shortcut: '⌘⇧L',
    keywords: 'theme light dark day night appearance',
    when: 'always'
  },
  {
    id: 'show-changes',
    title: '查看工作区变更',
    category: 'Git',
    keywords: 'git changes working tree diff',
    when: 'workspace'
  },
  {
    id: 'file-history',
    title: '当前文件历史',
    category: 'Git',
    keywords: 'git file history log',
    when: 'file'
  },
  {
    id: 'selection-history',
    title: '选区历史',
    category: 'Git',
    shortcut: '⌃⇧H',
    keywords: 'git selection line history log',
    when: 'file'
  },
  {
    id: 'refresh-git',
    title: '刷新 Git 状态',
    category: 'Git',
    shortcut: '⌘R',
    keywords: 'git refresh status',
    when: 'workspace'
  }
]

export function availableCommands(options: {
  hasWorkspace: boolean
  hasFile: boolean
}): CommandDescriptor[] {
  return COMMANDS.filter((command) => {
    if (command.when === 'workspace') return options.hasWorkspace
    if (command.when === 'file') return options.hasFile
    return true
  })
}
