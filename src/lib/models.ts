import * as monaco from 'monaco-editor/editor/editor.api'
import type { FileContent, SymbolInfo } from '@shared/types'
import { api } from './api'
import { languageForPath } from './lang'
import { toAbsolute } from './path'

interface ModelEntry {
  model: monaco.editor.ITextModel
  key: string
  usedAt: number
  file: FileContent | null
}

const cache = new Map<string, ModelEntry>()
const pinned = new Set<string>()
const MAX_MODELS = 24

export function modelKey(path: string, revision?: string): string {
  return revision ? `${path}@${revision}` : path
}

// 缓存键用绝对路径：工作区切换后相对路径会指向另一个仓库里的同名文件。
function cacheKey(path: string, revision?: string): string {
  return modelKey(toAbsolute(path), revision)
}

function detectIndentation(text: string): { tabSize: number; insertSpaces: boolean } {
  let tabs = 0
  let spaces = 0
  const counts = new Map<number, number>()
  for (const line of text.split('\n').slice(0, 300)) {
    if (!line.trim()) continue
    const match = line.match(/^(\s+)/)
    if (!match) continue
    if (match[1].includes('\t')) {
      tabs++
    } else {
      spaces++
      const size = match[1].length
      if (size === 2 || size === 4 || size === 8) counts.set(size, (counts.get(size) ?? 0) + 1)
    }
  }
  if (tabs > spaces) return { tabSize: 4, insertSpaces: false }
  let best = 2
  let bestCount = 0
  for (const [size, count] of counts) {
    if (count > bestCount) {
      best = size
      bestCount = count
    }
  }
  return { tabSize: best, insertSpaces: true }
}

function evict(): void {
  if (cache.size <= MAX_MODELS) return
  const entries = [...cache.values()].sort((a, b) => a.usedAt - b.usedAt)
  for (const entry of entries) {
    if (cache.size <= MAX_MODELS) break
    if (pinned.has(entry.key)) continue
    entry.model.dispose()
    cache.delete(entry.key)
  }
}

function uriFor(path: string, revision?: string): monaco.Uri {
  const uri = monaco.Uri.file(toAbsolute(path))
  return revision ? uri.with({ query: `rev=${encodeURIComponent(revision)}` }) : uri
}

export interface LoadedModel {
  model: monaco.editor.ITextModel
  file: FileContent | null
  revision?: string
}

export async function getWorkspaceModel(
  path: string,
  options: { revision?: string; repoRoot?: string; repoPath?: string } = {}
): Promise<LoadedModel> {
  const key = cacheKey(path, options.revision)
  const existing = cache.get(key)
  if (existing) {
    existing.usedAt = Date.now()
    return { model: existing.model, file: existing.file, revision: options.revision }
  }

  let content = ''
  let file: FileContent | null = null
  let language = languageForPath(path)
  if (options.revision && options.repoRoot && options.repoPath) {
    const data = await api.git.fileAtRev(options.repoRoot, options.revision, options.repoPath)
    content = data.content
    file = {
      path,
      content,
      size: data.size,
      mtimeMs: 0,
      language,
      isBinary: data.isBinary,
      truncated: data.truncated,
      revision: options.revision,
      revisionLabel: options.revision.slice(0, 7)
    }
  } else {
    file = await api.workspace.readFile(path)
    content = file.content
    language = file.language
  }

  const model = monaco.editor.createModel(content, language, uriFor(path, options.revision))
  if (language && language !== 'plaintext') {
    void import('./syntax').then((syntax) => syntax.highlightLanguage(language))
  }
  const indentation = detectIndentation(content)
  model.updateOptions(indentation)
  const entry: ModelEntry = { model, key, usedAt: Date.now(), file }
  cache.set(key, entry)
  evict()
  return { model, file, revision: options.revision }
}

export async function ensureWorkspaceModel(path: string): Promise<monaco.editor.ITextModel | null> {
  try {
    const loaded = await getWorkspaceModel(path)
    if (loaded.file?.isBinary) return null
    return loaded.model
  } catch {
    return null
  }
}

export function pinModel(path: string, revision?: string): void {
  pinned.add(cacheKey(path, revision))
}

export function unpinModel(path: string, revision?: string): void {
  pinned.delete(cacheKey(path, revision))
}

export async function reloadModel(path: string): Promise<FileContent | null> {
  const file = await api.workspace.readFile(path)
  const key = cacheKey(path)
  for (const entry of cache.values()) {
    if (entry.key === key) {
      entry.file = file
      if (entry.model.getValue() !== file.content) entry.model.setValue(file.content)
    }
  }
  return file
}

/** 外部改动后丢弃非活动标签的缓存，切回该标签时重新读盘。 */
export function invalidateModels(paths: string[]): void {
  if (!cache.size || !paths.length) return
  const changed = new Set(paths.map((path) => toAbsolute(path)))
  for (const [key, entry] of [...cache]) {
    if (!changed.has(entry.key)) continue
    // 正在编辑器里显示的模型由 reloadModel 原地刷新，这里不能 dispose。
    if (pinned.has(key)) continue
    entry.model.dispose()
    cache.delete(key)
  }
}

/** 工作区切换时清空模型缓存，避免旧仓库内容或路径串入新工作区。 */
export function clearModels(): void {
  for (const entry of cache.values()) entry.model.dispose()
  cache.clear()
  pinned.clear()
}

export type { SymbolInfo }
