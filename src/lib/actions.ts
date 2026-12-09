import { useEditorStore } from '@/store/editor'
import { api } from './api'
import { setWorkspaceRoot, toRelative } from './path'
import { useGitStore } from '@/store/git'
import { useUiStore } from '@/store/ui'
import { useWorkspaceStore } from '@/store/workspace'
import type { OpenFileOptions } from '@/store/editor'

export function syncWorkspace(): void {
  const workspace = useWorkspaceStore.getState().workspace
  if (!workspace) return
  useEditorStore.getState().enterWorkspace(workspace.path)
  useGitStore.getState().resetForWorkspace()
  // 面板里是旧工作区的路径和提交，不能留在新工作区的界面里。
  useUiStore.getState().closeReferences()
  useUiStore.getState().closeHistory()
}

export async function openWorkspaceWithSync(path: string): Promise<boolean> {
  const ok = await useWorkspaceStore.getState().openWorkspace(path)
  if (ok) {
    syncWorkspace()
    useUiStore.getState().setMode('code')
  }
  return ok
}

export async function chooseWorkspaceWithSync(): Promise<boolean> {
  const ok = await useWorkspaceStore.getState().chooseWorkspace()
  if (ok) {
    syncWorkspace()
    useUiStore.getState().setMode('code')
  }
  return ok
}

export async function openDroppedWithSync(path: string): Promise<void> {
  try {
    const result = await api.workspace.openDropped(path)
    useWorkspaceStore.getState().applyWorkspace(result.workspace)
    syncWorkspace()
    useUiStore.getState().setMode('code')
    if (result.file) {
      setWorkspaceRoot(result.workspace.path)
      const relative = toRelative(result.file)
      if (relative) {
        useEditorStore.getState().openFile(relative, { pin: true })
      }
    }
  } catch (error) {
    useUiStore
      .getState()
      .showToast(error instanceof Error ? error.message : String(error), 'error')
  }
}

export function openFile(path: string, options?: OpenFileOptions): void {
  useEditorStore.getState().openFile(path, options)
}

export function openFileFromSearch(path: string, line: number, column: number, endColumn?: number): void {
  useUiStore.getState().closeSearch()
  useEditorStore.getState().openFile(path, {
    line,
    column,
    endLine: line,
    endColumn,
    pin: true
  })
}

export function activeFile(): { path: string; revision?: string } | null {
  const state = useEditorStore.getState()
  const tab = state.tabs.find((item) => item.id === state.activeTabId)
  if (!tab) return null
  return { path: tab.path, revision: tab.revision }
}

export function showGitView(tab: 'history' | 'changes' = 'history'): void {
  const ui = useUiStore.getState()
  ui.setMode('git')
  useGitStore.getState().ensureRepo(activeFile()?.path ?? null)
  useGitStore.getState().setGitTab(tab)
}
