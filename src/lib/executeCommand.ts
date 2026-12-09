import { api } from './api'
import { absoluteForClipboard } from './path'
import { chooseWorkspaceWithSync, openWorkspaceWithSync, showGitView } from './actions'
import { triggerEditorAction } from './editorBridge'
import { findReferences, goToDefinition, showCallHierarchy, showSelectionHistory, showTypeHierarchy } from './navigate'
import { useEditorStore } from '@/store/editor'
import { useGitStore } from '@/store/git'
import { useUiStore } from '@/store/ui'
import { useWorkspaceStore } from '@/store/workspace'

function activeTab() {
  const state = useEditorStore.getState()
  return state.tabs.find((tab) => tab.id === state.activeTabId) ?? null
}

export function executeCommand(command: string, payload?: unknown): void {
  const ui = useUiStore.getState()
  const editor = useEditorStore.getState()
  const git = useGitStore.getState()
  const workspace = useWorkspaceStore.getState()
  const tab = activeTab()

  switch (command) {
    case 'open-folder':
      void chooseWorkspaceWithSync()
      break
    case 'open-workspace':
      if (typeof payload === 'string') void openWorkspaceWithSync(payload)
      break
    case 'quick-open':
      ui.openPalette('files')
      break
    case 'find-in-files':
      ui.openSearch()
      break
    case 'document-symbols':
      if (!tab) return ui.showToast('请先打开一个文件', 'error')
      ui.openPalette('symbols')
      break
    case 'workspace-symbols':
      if (!workspace.workspace) return ui.showToast('请先打开文件夹', 'error')
      ui.openPalette('workspace')
      break
    case 'go-to-line':
      if (!tab) return ui.showToast('请先打开一个文件', 'error')
      ui.openPalette('line')
      break
    case 'find':
      triggerEditorAction('actions.find')
      break
    case 'copy-path':
      if (!tab) return
      void navigator.clipboard
        .writeText(tab.path)
        .then(() => ui.showToast('路径已复制', 'success'))
        .catch(() => ui.showToast('复制失败', 'error'))
      break
    case 'copy-absolute-path':
      if (!tab) return
      void navigator.clipboard
        .writeText(absoluteForClipboard(tab.path))
        .then(() => ui.showToast('绝对路径已复制', 'success'))
        .catch(() => ui.showToast('复制失败', 'error'))
      break
    case 'reveal':
      if (tab) void api.workspace.reveal(tab.path)
      break
    case 'back':
      editor.navigateBack()
      break
    case 'forward':
      editor.navigateForward()
      break
    case 'toggle-sidebar':
      ui.toggleSidebar()
      break
    case 'toggle-zen':
      if (workspace.workspace) ui.toggleZenMode()
      break
    case 'toggle-theme':
      ui.toggleTheme()
      break
    case 'show-code':
      ui.setMode('code')
      break
    case 'command-palette':
      ui.openPalette('commands')
      break
    case 'recent-files':
      ui.openPalette('recent')
      break
    case 'goto-definition':
      goToDefinition()
      break
    case 'find-references':
      void findReferences()
      break
    case 'type-hierarchy':
      void showTypeHierarchy()
      break
    case 'call-hierarchy':
      void showCallHierarchy()
      break
    case 'selection-history':
      showSelectionHistory()
      break
    case 'toggle-word-wrap':
      editor.toggleWordWrap()
      break
    case 'toggle-minimap':
      editor.toggleMinimap()
      break
    case 'toggle-blame':
      if (!tab) return ui.showToast('请先打开一个文件', 'error')
      if (tab.revision) return ui.showToast('历史版本不支持 Blame', 'error')
      editor.toggleBlame()
      break
    case 'increase-font':
      editor.setFontSize(editor.fontSize + 1)
      break
    case 'decrease-font':
      editor.setFontSize(editor.fontSize - 1)
      break
    case 'reset-font':
      editor.setFontSize(13)
      break
    case 'show-shortcuts':
      ui.setShortcutsOpen(true)
      break
    case 'show-git':
      showGitView('history')
      break
    case 'show-changes':
      showGitView('changes')
      break
    case 'file-history':
      if (!tab) return ui.showToast('请先打开一个文件', 'error')
      if (tab.revision) return ui.showToast('历史版本没有文件历史', 'error')
      if (ui.mode === 'git') void git.openFileHistory(tab.path)
      else void git.peekHistory(tab.path)
      break
    case 'refresh-git':
      void git.refresh()
      break
    case 'close-tab':
      if (editor.activeTabId) editor.closeTab(editor.activeTabId)
      break
    default:
      break
  }
}
