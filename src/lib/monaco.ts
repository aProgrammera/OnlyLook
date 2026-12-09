import type { Theme } from './theme'

/**
 * Monaco（含 Shiki 语法高亮）体积很大，只在真正需要编辑器时才加载。
 * 启动路径里只保留这个轻量入口，避免把 ~6MB 的编辑器代码带进首屏。
 */
export type MonacoRuntime = typeof import('./monacoRuntime')

let pending: Promise<MonacoRuntime> | null = null
let loaded: MonacoRuntime | null = null

export function loadMonaco(): Promise<MonacoRuntime> {
  pending ??= import('./monacoRuntime').then(async (module) => {
    await module.setupMonaco()
    loaded = module
    return module
  })
  return pending
}

/** 空闲时预热编辑器代码块，让第一次打开文件几乎无等待。 */
export function prefetchMonaco(): void {
  if (pending) return
  void loadMonaco().catch(() => undefined)
}

/** Monaco 没加载过就不可能有缓存模型，直接跳过，避免为了失效缓存把编辑器拉进首屏。 */
export function invalidateLoadedModels(paths: string[]): void {
  loaded?.invalidateModels(paths)
}

export function setEditorTheme(theme: Theme): void {
  if (!loaded) return
  loaded.setEditorTheme(theme)
}
