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

// 同一个 key 的并发加载共用一次读取，否则会对同一个 URI 重复 createModel。
const inflight = new Map<string, { task: Promise<LoadedModel>; stale: boolean }>()
// clearModels 递增：工作区切换前发起的加载回来后据此作废。
let generation = 0
// 同一路径的重载只认最后一次读盘结果。
const reloadSerial = new Map<string, number>()

export class ModelLoadCanceled extends Error {
  constructor() {
    super('模型加载已取消')
    this.name = 'ModelLoadCanceled'
  }
}

export function isModelLoadCanceled(error: unknown): boolean {
  return error instanceof ModelLoadCanceled
}

type ModelOptions = { revision?: string; repoRoot?: string; repoPath?: string }

async function readContent(
  path: string,
  options: ModelOptions
): Promise<{ file: FileContent; content: string; language: string }> {
  if (options.revision) {
    if (!options.repoRoot || !options.repoPath) {
      throw new Error('历史版本缺少仓库信息')
    }
    const data = await api.git.fileAtRev(options.repoRoot, options.revision, options.repoPath)
    const file: FileContent = {
      path,
      content: data.content,
      size: data.size,
      mtimeMs: 0,
      language: data.language,
      isBinary: data.isBinary,
      truncated: data.truncated,
      encoding: data.encoding,
      revision: options.revision,
      revisionLabel: options.revision.slice(0, 7)
    }
    return { file, content: data.content, language: data.language }
  }
  const file = await api.workspace.readFile(path)
  return { file, content: file.content, language: file.language }
}

async function loadModel(
  key: string,
  path: string,
  options: ModelOptions,
  entry: { stale: boolean }
): Promise<LoadedModel> {
  const started = generation
  let data = await readContent(path, options)
  // 读盘期间文件又被改写：内容已经过时，重读一次（有上限，避免被持续写入的文件拖住）。
  for (let retry = 0; entry.stale && retry < 2; retry++) {
    entry.stale = false
    data = await readContent(path, options)
  }
  if (started !== generation) throw new ModelLoadCanceled()

  const { file, content, language } = data
  const model = monaco.editor.createModel(content, language, uriFor(path, options.revision))
  if (language && language !== 'plaintext') {
    void import('./syntax').then((syntax) => syntax.highlightLanguage(language))
  }
  model.updateOptions(detectIndentation(content))
  cache.set(key, { model, key, usedAt: Date.now(), file })
  evict()
  return { model, file, revision: options.revision }
}

export function getWorkspaceModel(path: string, options: ModelOptions = {}): Promise<LoadedModel> {
  const key = cacheKey(path, options.revision)
  const existing = cache.get(key)
  if (existing) {
    existing.usedAt = Date.now()
    return Promise.resolve({ model: existing.model, file: existing.file, revision: options.revision })
  }
  const pending = inflight.get(key)
  if (pending) return pending.task

  const entry = { stale: false, task: null as unknown as Promise<LoadedModel> }
  entry.task = loadModel(key, path, options, entry).finally(() => {
    if (inflight.get(key) === entry) inflight.delete(key)
  })
  inflight.set(key, entry)
  return entry.task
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

function sameFile(a: FileContent | null, b: FileContent): boolean {
  return (
    a !== null &&
    a.content === b.content &&
    a.isBinary === b.isBinary &&
    a.truncated === b.truncated &&
    a.encoding === b.encoding &&
    a.language === b.language
  )
}

/** changed 为 false 说明内容与展示相关的元数据都没变（例如只是 mtime 被 touch）。 */
export async function reloadModel(path: string): Promise<{ file: FileContent; changed: boolean }> {
  // 读盘期间工作区可能切换，缓存键必须在 await 之前按当时的根目录算好。
  const key = cacheKey(path)
  const serial = (reloadSerial.get(key) ?? 0) + 1
  reloadSerial.set(key, serial)
  const started = generation
  const file = await api.workspace.readFile(path)
  if (reloadSerial.get(key) === serial) reloadSerial.delete(key)
  else return { file, changed: false }
  if (started !== generation) return { file, changed: false }
  const entry = cache.get(key)
  if (!entry) return { file, changed: false }
  const changed = !sameFile(entry.file, file) || entry.model.getValue() !== file.content
  entry.file = file
  if (entry.model.getValue() !== file.content) entry.model.setValue(file.content)
  return { file, changed }
}

/** 外部改动后丢弃非活动标签的缓存，切回该标签时重新读盘。 */
export function invalidateModels(paths: string[]): void {
  if (!paths.length) return
  const changed = new Set(paths.map((path) => toAbsolute(path)))
  for (const [key, entry] of [...inflight]) {
    // 工作区文件的 key 就是绝对路径；带版本号的历史内容不会被外部改动影响。
    if (changed.has(key)) entry.stale = true
  }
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
  generation += 1
  inflight.clear()
  reloadSerial.clear()
  for (const entry of cache.values()) entry.model.dispose()
  cache.clear()
  pinned.clear()
}

export type { SymbolInfo }
