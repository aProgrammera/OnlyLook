import type * as Monaco from 'monaco-editor/editor/editor.api'
import { createHighlighterCore, type HighlighterCore } from 'shiki/core'
import { createOnigurumaEngine } from 'shiki/engine/oniguruma'
import { shikiToMonaco } from '@shikijs/monaco'
import kanagawaDragon from 'shiki/themes/kanagawa-dragon.mjs'
import kanagawaLotus from 'shiki/themes/kanagawa-lotus.mjs'

export interface SyntaxHost {
  monaco: typeof Monaco
  /** shikiToMonaco 会覆盖主题，加载完需要恢复带界面配色的主题。 */
  refreshThemes: () => void
}

type LangModule = { default: Parameters<HighlighterCore['loadLanguage']>[0] }

const LOADERS: Record<string, () => Promise<LangModule>> = {
  java: () => import('shiki/langs/java.mjs'),
  kotlin: () => import('shiki/langs/kotlin.mjs'),
  groovy: () => import('shiki/langs/groovy.mjs'),
  typescript: () => import('shiki/langs/typescript.mjs'),
  javascript: () => import('shiki/langs/javascript.mjs'),
  vue: () => import('shiki/langs/vue.mjs'),
  svelte: () => import('shiki/langs/svelte.mjs'),
  python: () => import('shiki/langs/python.mjs'),
  go: () => import('shiki/langs/go.mjs'),
  rust: () => import('shiki/langs/rust.mjs'),
  c: () => import('shiki/langs/c.mjs'),
  cpp: () => import('shiki/langs/cpp.mjs'),
  csharp: () => import('shiki/langs/csharp.mjs'),
  sql: () => import('shiki/langs/sql.mjs'),
  xml: () => import('shiki/langs/xml.mjs'),
  markdown: () => import('shiki/langs/markdown.mjs'),
  json: () => import('shiki/langs/json.mjs'),
  yaml: () => import('shiki/langs/yaml.mjs'),
  shellscript: () => import('shiki/langs/shellscript.mjs'),
  powershell: () => import('shiki/langs/powershell.mjs'),
  css: () => import('shiki/langs/css.mjs'),
  scss: () => import('shiki/langs/scss.mjs'),
  less: () => import('shiki/langs/less.mjs'),
  html: () => import('shiki/langs/html.mjs'),
  properties: () => import('shiki/langs/properties.mjs'),
  ini: () => import('shiki/langs/ini.mjs'),
  toml: () => import('shiki/langs/toml.mjs'),
  dockerfile: () => import('shiki/langs/dockerfile.mjs'),
  proto: () => import('shiki/langs/proto.mjs'),
  graphql: () => import('shiki/langs/graphql.mjs'),
  lua: () => import('shiki/langs/lua.mjs'),
  php: () => import('shiki/langs/php.mjs'),
  ruby: () => import('shiki/langs/ruby.mjs'),
  swift: () => import('shiki/langs/swift.mjs'),
  scala: () => import('shiki/langs/scala.mjs'),
  diff: () => import('shiki/langs/diff.mjs'),
  makefile: () => import('shiki/langs/makefile.mjs')
}

let highlighter: HighlighterCore | null = null
let host: SyntaxHost | null = null
let installing: Promise<void> | null = null
const loaded = new Set<string>()
const loading = new Map<string, Promise<void>>()
const queued: string[] = []

export function installSyntax(next: SyntaxHost): Promise<void> {
  host = next
  installing ??= (async () => {
    highlighter = await createHighlighterCore({
      themes: [kanagawaDragon, kanagawaLotus],
      langs: [],
      engine: createOnigurumaEngine(import('shiki/wasm'))
    })
    next.refreshThemes()
    await Promise.all(queued.splice(0).map((language) => loadLanguage(language)))
  })()
  return installing
}

async function loadLanguage(language: string): Promise<void> {
  if (!highlighter || !host || loaded.has(language) || !LOADERS[language]) return
  const pending = loading.get(language)
  if (pending) return pending
  const task = (async () => {
    const mod = await LOADERS[language]()
    if (!highlighter || !host || loaded.has(language)) return
    await highlighter.loadLanguage(mod.default)
    loaded.add(language)
    shikiToMonaco(highlighter, host.monaco)
    host.refreshThemes()
  })().catch(() => {
    loading.delete(language)
  })
  loading.set(language, task)
  return task
}

/** 只装当前文件需要的语法，避免一启动就把几十套语法分析器驻进内存。 */
export function highlightLanguage(language: string): Promise<void> {
  if (!language || language === 'plaintext' || !LOADERS[language]) return Promise.resolve()
  if (!installing) {
    queued.push(language)
    return Promise.resolve()
  }
  return installing.then(() => loadLanguage(language))
}
