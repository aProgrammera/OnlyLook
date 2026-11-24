import * as monaco from 'monaco-editor/editor/editor.api'
import 'monaco-editor/editor/contrib/find/browser/findController'
import 'monaco-editor/editor/contrib/folding/browser/folding'
import 'monaco-editor/editor/contrib/contextmenu/browser/contextmenu'
import 'monaco-editor/editor/contrib/hover/browser/hoverContribution'
import 'monaco-editor/editor/contrib/wordHighlighter/browser/wordHighlighter'
import 'monaco-editor/editor/contrib/multicursor/browser/multicursor'
import 'monaco-editor/editor/contrib/bracketMatching/browser/bracketMatching'
import 'monaco-editor/editor/contrib/indentation/browser/indentation'
import 'monaco-editor/editor/contrib/caretOperations/browser/caretOperations'
import 'monaco-editor/editor/contrib/clipboard/browser/clipboard'
import 'monaco-editor/editor/contrib/wordOperations/browser/wordOperations'
import 'monaco-editor/editor/contrib/linesOperations/browser/linesOperations'
import 'monaco-editor/editor/contrib/links/browser/links'
import 'monaco-editor/editor/contrib/stickyScroll/browser/stickyScrollContribution'
import 'monaco-editor/editor/contrib/gotoSymbol/browser/goToCommands'
import 'monaco-editor/editor/contrib/gotoSymbol/browser/link/goToDefinitionAtPosition'
import 'monaco-editor/editor/contrib/inlayHints/browser/inlayHintsContribution'
import 'monaco-editor/editor/contrib/suggest/browser/suggestController'
import EditorWorker from 'monaco-editor/editor/editor.worker?worker'
import kanagawaDragon from 'shiki/themes/kanagawa-dragon.mjs'
import kanagawaLotus from 'shiki/themes/kanagawa-lotus.mjs'
import type { SymbolInfo } from '@shared/types'
import { api } from './api'
import { blameAt, blameLabel, blameMarkdown, blamePath, openLineHistory, setBlameHintsRefresher } from './blame'
import { getOpenLocationHandler } from './editorBridge'
import { ensureWorkspaceModel } from './models'
import { toAbsolute, toRelative } from './path'
import { MONACO_LANGUAGES } from './lang'
import { loadTheme, type Theme } from './theme'

const DARK_THEME = 'kanagawa-dragon'
const LIGHT_THEME = 'kanagawa-lotus'
let initialized: Promise<void> | null = null

const workerScope = self as unknown as {
  MonacoEnvironment?: { getWorker: () => Worker }
}
workerScope.MonacoEnvironment = {
  getWorker: () => new EditorWorker()
}

const BRACKET_CONFIG = {
  brackets: [
    ['{', '}'],
    ['[', ']'],
    ['(', ')']
  ] as [string, string][],
  autoClosingPairs: [
    { open: '{', close: '}' },
    { open: '[', close: ']' },
    { open: '(', close: ')' },
    { open: '"', close: '"' },
    { open: "'", close: "'" },
    { open: '`', close: '`' }
  ],
  surroundingPairs: [
    { open: '{', close: '}' },
    { open: '[', close: ']' },
    { open: '(', close: ')' },
    { open: '"', close: '"' },
    { open: "'", close: "'" },
    { open: '`', close: '`' }
  ]
}

const BRACE_INDENT = {
  increaseIndentPattern: /^.*\{[^}"']*$/,
  decreaseIndentPattern: /^\s*\}/,
  indentNextLinePattern: /^\s*(if|for|while|switch|catch|try|else|do|function|class|interface).*[{(]\s*$/,
  unIndentedLinePattern: /^\s*(else|catch|finally|\}|\]|\))/
}

const PYTHON_INDENT = {
  increaseIndentPattern: /^\s*(class|def|if|elif|else|for|while|try|except|finally|with|async\s+def|async\s+with|async\s+for|match|case)\b.*:\s*$/,
  decreaseIndentPattern: /^\s*(elif|else|except|finally|case)\b.*:\s*$/
}

function configureLanguage(
  id: string,
  comments: { line?: string; block?: [string, string] },
  indent?: monaco.languages.IndentationRule,
  extra?: Partial<monaco.languages.LanguageConfiguration>
): void {
  monaco.languages.setLanguageConfiguration(id, {
    comments: {
      lineComment: comments.line,
      blockComment: comments.block
    },
    ...BRACKET_CONFIG,
    indentationRules: indent,
    folding: {
      markers: {
        start: /^\s*#?region\b/,
        end: /^\s*#?endregion\b/
      }
    },
    ...extra
  })
}

function registerLanguages(): void {
  const existing = new Set(monaco.languages.getLanguages().map((language) => language.id))
  for (const language of MONACO_LANGUAGES) {
    if (!existing.has(language.id)) {
      monaco.languages.register({
        id: language.id,
        extensions: language.extensions,
        aliases: language.aliases
      })
    }
  }

  const slash = { line: '//', block: ['/*', '*/'] as [string, string] }
  for (const id of [
    'java',
    'kotlin',
    'groovy',
    'typescript',
    'javascript',
    'c',
    'cpp',
    'csharp',
    'go',
    'rust',
    'php',
    'swift',
    'scala',
    'scss',
    'less'
  ]) {
    configureLanguage(id, slash, BRACE_INDENT)
  }
  configureLanguage('vue', { block: ['<!--', '-->'] }, BRACE_INDENT)
  configureLanguage('svelte', { block: ['<!--', '-->'] }, BRACE_INDENT)
  configureLanguage('css', { block: ['/*', '*/'] }, BRACE_INDENT)
  configureLanguage('json', { line: '//', block: ['/*', '*/'] }, BRACE_INDENT)
  configureLanguage('html', { block: ['<!--', '-->'] })
  configureLanguage('xml', { block: ['<!--', '-->'] })
  configureLanguage('sql', { line: '--', block: ['/*', '*/'] }, BRACE_INDENT)
  configureLanguage('python', { line: '#' }, PYTHON_INDENT)
  configureLanguage('ruby', { line: '#', block: ['=begin', '=end'] }, PYTHON_INDENT)
  configureLanguage('shellscript', { line: '#' })
  configureLanguage('powershell', { line: '#', block: ['<#', '#>'] })
  configureLanguage('yaml', { line: '#' })
  configureLanguage('properties', { line: '#' })
  configureLanguage('ini', { line: '#' })
  configureLanguage('toml', { line: '#' })
  configureLanguage('dockerfile', { line: '#' })
  configureLanguage('makefile', { line: '#' })
  configureLanguage('graphql', { line: '#' })
  configureLanguage('lua', { line: '--', block: ['--[[', ']]'] })
  configureLanguage('markdown', { block: ['<!--', '-->'] })
  configureLanguage('diff', {})
  configureLanguage('proto', slash, BRACE_INDENT)
}

const darkColors: Record<string, string> = {
  'editor.background': '#181616',
  'editor.foreground': '#c5c9c5',
  'editor.lineHighlightBackground': '#211f1d',
  'editor.lineHighlightBorder': '#00000000',
  'editor.selectionBackground': '#2d4f67',
  'editor.selectionHighlightBackground': '#2d4f6740',
  'editor.selectionHighlightBorder': '#00000000',
  'editor.inactiveSelectionBackground': '#2d4f6740',
  'editor.wordHighlightBackground': '#39383666',
  'editor.wordHighlightStrongBackground': '#39383699',
  'editor.findMatchBackground': '#2d4f67',
  'editor.findMatchBorder': '#c8c093',
  'editor.findMatchHighlightBackground': '#2d4f6766',
  'editor.findRangeHighlightBackground': '#2a2725',
  'editor.rangeHighlightBackground': '#2a272566',
  'editorInlayHint.background': '#00000000',
  'editorInlayHint.foreground': '#6f736e',
  'editorInlayHint.typeForeground': '#6f736e',
  'editorInlayHint.parameterForeground': '#6f736e',
  'editorCursor.foreground': '#c8c093',
  'editorCursor.background': '#181616',
  'editorLineNumber.foreground': '#4e4a45',
  'editorLineNumber.activeForeground': '#c8c093',
  'editorGutter.background': '#181616',
  'editorGutter.foldingControlForeground': '#6f736e',
  'editorIndentGuide.background1': '#24211f',
  'editorIndentGuide.activeBackground1': '#3a3530',
  'editorWhitespace.foreground': '#2a2725',
  'editorBracketMatch.background': '#2d4f6740',
  'editorBracketMatch.border': '#8ba4b0',
  'editorBracketHighlight.foreground1': '#8ba4b0',
  'editorBracketHighlight.foreground2': '#c4b28a',
  'editorBracketHighlight.foreground3': '#a292a3',
  'editorBracketHighlight.foreground4': '#87a987',
  'editorBracketHighlight.foreground5': '#c4746e',
  'editorBracketHighlight.foreground6': '#7aa89f',
  'editorBracketPairGuide.activeBackground1': '#3a3530',
  'editorBracketPairGuide.background1': '#24211f',
  'editorWidget.background': '#1c1a18',
  'editorWidget.border': '#2c2926',
  'editorWidget.foreground': '#c5c9c5',
  'editorHoverWidget.background': '#1c1a18',
  'editorHoverWidget.border': '#2c2926',
  'editorHoverWidget.foreground': '#c5c9c5',
  'editorHoverWidget.highlightForeground': '#c8c093',
  'editorHoverWidget.statusBarBackground': '#232120',
  'editorSuggestWidget.background': '#1c1a18',
  'editorSuggestWidget.border': '#2c2926',
  'editorSuggestWidget.selectedBackground': '#2d4f67',
  'editorSuggestWidget.highlightForeground': '#c8c093',
  'editorStickyScroll.background': '#1b1918',
  'editorStickyScrollHover.background': '#232120',
  'editorStickyScroll.border': '#2a2725',
  'editorStickyScroll.shadow': '#00000000',
  'editorOverviewRuler.border': '#00000000',
  'editorOverviewRuler.findMatchForeground': '#c8c093',
  'editorOverviewRuler.selectionHighlightForeground': '#8ba4b0',
  'minimap.background': '#181616',
  'minimap.selectionHighlight': '#2d4f67',
  'minimap.findMatchHighlight': '#c8c093',
  'minimap.errorHighlight': '#c4746e',
  'minimap.warningHighlight': '#c4b28a',
  'scrollbar.shadow': '#00000000',
  'scrollbarSlider.background': '#3a353055',
  'scrollbarSlider.hoverBackground': '#4a443e88',
  'scrollbarSlider.activeBackground': '#5a534b99',
  'peekView.border': '#3a3530',
  'peekViewEditor.background': '#141312',
  'peekViewEditorGutter.background': '#141312',
  'peekViewEditor.matchHighlightBackground': '#2d4f67',
  'peekViewEditor.matchHighlightBorder': '#c8c093',
  'peekViewResult.background': '#121110',
  'peekViewResult.fileForeground': '#c8c093',
  'peekViewResult.lineForeground': '#9a9d97',
  'peekViewResult.matchHighlightBackground': '#2d4f67',
  'peekViewResult.selectionBackground': '#2d4f67',
  'peekViewResult.selectionForeground': '#e6e2d3',
  'peekViewTitle.background': '#1c1a18',
  'peekViewTitleDescription.foreground': '#9a9d97',
  'peekViewTitleLabel.foreground': '#e6e2d3',
  'diffEditor.insertedTextBackground': '#2b3b2a99',
  'diffEditor.removedTextBackground': '#4a2a2a99',
  'diffEditor.insertedLineBackground': '#20301f66',
  'diffEditor.removedLineBackground': '#3a222266',
  'diffEditor.border': '#2a2725',
  'diffEditor.diagonalFill': '#1d1b1a',
  'diffEditorOverview.insertedForeground': '#87a987',
  'diffEditorOverview.removedForeground': '#c4746e',
  'editorError.foreground': '#c4746e',
  'editorWarning.foreground': '#c4b28a',
  'editorInfo.foreground': '#8ba4b0',
  'input.background': '#141312',
  'input.border': '#2c2926',
  'input.foreground': '#c5c9c5',
  'focusBorder': '#3a3530',
  'menu.background': '#1c1a18',
  'menu.foreground': '#c5c9c5',
  'menu.selectionBackground': '#2d4f67',
  'menu.selectionForeground': '#e6e2d3',
  'menu.border': '#2c2926'
}

const lightColors: Record<string, string> = {
  'editor.background': '#fbfaf7',
  'editor.foreground': '#343835',
  'editor.lineHighlightBackground': '#f3f0e9',
  'editor.lineHighlightBorder': '#00000000',
  'editor.selectionBackground': '#cfe0ea',
  'editor.selectionHighlightBackground': '#cfe0ea66',
  'editor.selectionHighlightBorder': '#00000000',
  'editor.inactiveSelectionBackground': '#cfe0ea66',
  'editor.wordHighlightBackground': '#ded9cc88',
  'editor.wordHighlightStrongBackground': '#ded9ccbb',
  'editor.findMatchBackground': '#f2d98b',
  'editor.findMatchBorder': '#a56a00',
  'editor.findMatchHighlightBackground': '#f2d98b66',
  'editor.findRangeHighlightBackground': '#efece3',
  'editor.rangeHighlightBackground': '#efece366',
  'editorInlayHint.background': '#00000000',
  'editorInlayHint.foreground': '#9a9d97',
  'editorInlayHint.typeForeground': '#9a9d97',
  'editorInlayHint.parameterForeground': '#9a9d97',
  'editorCursor.foreground': '#8b6f2f',
  'editorCursor.background': '#fbfaf7',
  'editorLineNumber.foreground': '#a7a294',
  'editorLineNumber.activeForeground': '#8b6f2f',
  'editorGutter.background': '#fbfaf7',
  'editorGutter.foldingControlForeground': '#8b877c',
  'editorIndentGuide.background1': '#ebe7de',
  'editorIndentGuide.activeBackground1': '#d5cfc2',
  'editorWhitespace.foreground': '#e3dfd5',
  'editorBracketMatch.background': '#cfe0ea66',
  'editorBracketMatch.border': '#4d699b',
  'editorBracketHighlight.foreground1': '#4d699b',
  'editorBracketHighlight.foreground2': '#cc6d00',
  'editorBracketHighlight.foreground3': '#624c83',
  'editorBracketHighlight.foreground4': '#b35b79',
  'editorBracketHighlight.foreground5': '#77713f',
  'editorBracketHighlight.foreground6': '#597b75',
  'editorBracketPairGuide.activeBackground1': '#d5cfc2',
  'editorBracketPairGuide.background1': '#ebe7de',
  'editorWidget.background': '#ffffff',
  'editorWidget.border': '#ddd9d0',
  'editorWidget.foreground': '#343835',
  'editorHoverWidget.background': '#ffffff',
  'editorHoverWidget.border': '#ddd9d0',
  'editorHoverWidget.foreground': '#343835',
  'editorHoverWidget.highlightForeground': '#8b6f2f',
  'editorHoverWidget.statusBarBackground': '#f2efe8',
  'editorSuggestWidget.background': '#ffffff',
  'editorSuggestWidget.border': '#ddd9d0',
  'editorSuggestWidget.selectedBackground': '#d8e4ea',
  'editorSuggestWidget.highlightForeground': '#8b6f2f',
  'editorStickyScroll.background': '#f6f3ec',
  'editorStickyScrollHover.background': '#efece3',
  'editorStickyScroll.border': '#e8e5de',
  'editorStickyScroll.shadow': '#00000000',
  'editorOverviewRuler.border': '#00000000',
  'editorOverviewRuler.findMatchForeground': '#a56a00',
  'editorOverviewRuler.selectionHighlightForeground': '#4d699b',
  'minimap.background': '#fbfaf7',
  'minimap.selectionHighlight': '#cfe0ea',
  'minimap.findMatchHighlight': '#a56a00',
  'minimap.errorHighlight': '#b34a44',
  'minimap.warningHighlight': '#a56a00',
  'scrollbar.shadow': '#00000000',
  'scrollbarSlider.background': '#b9b3a755',
  'scrollbarSlider.hoverBackground': '#a9a29488',
  'scrollbarSlider.activeBackground': '#8e877999',
  'peekView.border': '#d5cfc2',
  'peekViewEditor.background': '#f6f3ec',
  'peekViewEditorGutter.background': '#f6f3ec',
  'peekViewEditor.matchHighlightBackground': '#f2d98b',
  'peekViewEditor.matchHighlightBorder': '#a56a00',
  'peekViewResult.background': '#ffffff',
  'peekViewResult.fileForeground': '#8b6f2f',
  'peekViewResult.lineForeground': '#5d635e',
  'peekViewResult.matchHighlightBackground': '#f2d98b',
  'peekViewResult.selectionBackground': '#d8e4ea',
  'peekViewResult.selectionForeground': '#1d211e',
  'peekViewTitle.background': '#f2efe8',
  'peekViewTitleDescription.foreground': '#5d635e',
  'peekViewTitleLabel.foreground': '#1d211e',
  'diffEditor.insertedTextBackground': '#b7d0ae99',
  'diffEditor.removedTextBackground': '#e8b4ae99',
  'diffEditor.insertedLineBackground': '#dcecd866',
  'diffEditor.removedLineBackground': '#f6dcd866',
  'diffEditor.border': '#ddd9d0',
  'diffEditor.diagonalFill': '#f0ede6',
  'diffEditorOverview.insertedForeground': '#5f7f55',
  'diffEditorOverview.removedForeground': '#b34a44',
  'editorError.foreground': '#b34a44',
  'editorWarning.foreground': '#a56a00',
  'editorInfo.foreground': '#4d699b',
  'input.background': '#ffffff',
  'input.border': '#ddd9d0',
  'input.foreground': '#343835',
  'focusBorder': '#b9b2a3',
  'menu.background': '#ffffff',
  'menu.foreground': '#343835',
  'menu.selectionBackground': '#d8e4ea',
  'menu.selectionForeground': '#1d211e',
  'menu.border': '#ddd9d0'
}

interface RawThemeEntry {
  scope?: string | string[]
  settings?: { foreground?: string; background?: string; fontStyle?: string }
}

interface RawTheme {
  type?: string
  colors?: Record<string, string>
  settings?: RawThemeEntry[]
  tokenColors?: RawThemeEntry[]
}

function normalizeColor(color: string | undefined): string | undefined {
  if (!color) return undefined
  let value = color.startsWith('#') ? color.slice(1) : color
  value = value.toLowerCase()
  if (value.length === 3 || value.length === 4) {
    value = value
      .split('')
      .map((part) => part + part)
      .join('')
  }
  return value
}

function themeRules(theme: RawTheme): monaco.editor.ITokenThemeRule[] {
  const rules: monaco.editor.ITokenThemeRule[] = []
  for (const entry of theme.settings ?? theme.tokenColors ?? []) {
    const scopes = Array.isArray(entry.scope) ? entry.scope : entry.scope ? [entry.scope] : []
    if (!scopes.length) continue
    const settings = entry.settings ?? {}
    const foreground = normalizeColor(settings.foreground)
    const background = normalizeColor(settings.background)
    if (!foreground && !background && !settings.fontStyle) continue
    for (const scope of scopes) {
      rules.push({ token: scope, foreground, background, fontStyle: settings.fontStyle })
    }
  }
  return rules
}

function defineEditorThemes(): void {
  for (const [id, raw, colors] of [
    [DARK_THEME, kanagawaDragon as RawTheme, darkColors],
    [LIGHT_THEME, kanagawaLotus as RawTheme, lightColors]
  ] as const) {
    const themeColors = Object.fromEntries(
      Object.entries(raw.colors ?? {}).map(([key, value]) => [
        key,
        `#${normalizeColor(value) ?? value}`
      ])
    )
    monaco.editor.defineTheme(id, {
      base: raw.type === 'light' ? 'vs' : 'vs-dark',
      inherit: false,
      rules: themeRules(raw),
      colors: { ...themeColors, ...colors }
    })
  }
}

function applyEditorTheme(): void {
  monaco.editor.setTheme(loadTheme() === 'light' ? LIGHT_THEME : DARK_THEME)
}

export function setupMonaco(): Promise<void> {
  if (initialized) return initialized
  initialized = (async () => {
    registerLanguages()
    defineEditorThemes()
    applyEditorTheme()
    registerProviders()

    // 先只装着色引擎。具体语言等文件打开时再加载，避免一次驻入全部语法。
    void import('./syntax')
      .then((syntax) =>
        syntax.installSyntax({
          monaco,
          refreshThemes: () => {
            defineEditorThemes()
            applyEditorTheme()
          }
        })
      )
      .catch((error) => {
        console.error('语法高亮加载失败', error)
      })
  })()
  return initialized
}

export function highlightLanguage(language: string): void {
  void import('./syntax').then((syntax) => syntax.highlightLanguage(language))
}

export function setEditorTheme(theme: Theme): void {
  if (!initialized) return
  monaco.editor.setTheme(theme === 'light' ? LIGHT_THEME : DARK_THEME)
}

function symbolKind(kind: string): monaco.languages.SymbolKind {
  const map: Record<string, monaco.languages.SymbolKind> = {
    class: monaco.languages.SymbolKind.Class,
    interface: monaco.languages.SymbolKind.Interface,
    enum: monaco.languages.SymbolKind.Enum,
    enumMember: monaco.languages.SymbolKind.EnumMember,
    record: monaco.languages.SymbolKind.Struct,
    annotation: monaco.languages.SymbolKind.Interface,
    method: monaco.languages.SymbolKind.Method,
    function: monaco.languages.SymbolKind.Function,
    constructor: monaco.languages.SymbolKind.Constructor,
    field: monaco.languages.SymbolKind.Field,
    property: monaco.languages.SymbolKind.Property,
    variable: monaco.languages.SymbolKind.Variable,
    constant: monaco.languages.SymbolKind.Constant,
    type: monaco.languages.SymbolKind.TypeParameter,
    component: monaco.languages.SymbolKind.Class,
    table: monaco.languages.SymbolKind.Struct,
    view: monaco.languages.SymbolKind.Struct,
    procedure: monaco.languages.SymbolKind.Function,
    statement: monaco.languages.SymbolKind.Function,
    heading: monaco.languages.SymbolKind.String,
    module: monaco.languages.SymbolKind.Module,
    package: monaco.languages.SymbolKind.Package,
    file: monaco.languages.SymbolKind.File
  }
  return map[kind] ?? monaco.languages.SymbolKind.Variable
}

function documentSymbols(symbols: SymbolInfo[]): monaco.languages.DocumentSymbol[] {
  const nodes = symbols
    .slice()
    .sort((a, b) => a.line - b.line || a.column - b.column)
    .map((symbol) => ({
      symbol,
      children: [] as monaco.languages.DocumentSymbol[],
      node: {
        name: symbol.name,
        detail: symbol.container ? symbol.container : '',
        kind: symbolKind(symbol.kind),
        range: new monaco.Range(
          symbol.line,
          symbol.column,
          Math.max(symbol.endLine, symbol.line),
          Math.max(symbol.endColumn, symbol.column + 1)
        ),
        selectionRange: new monaco.Range(
          symbol.line,
          symbol.column,
          symbol.line,
          symbol.column + Math.max(1, symbol.name.length)
        ),
        children: [] as monaco.languages.DocumentSymbol[],
        tags: []
      }
    }))
  const roots: monaco.languages.DocumentSymbol[] = []
  for (let i = 0; i < nodes.length; i++) {
    const node = nodes[i]
    const parentName = node.symbol.container?.split('.').pop()
    if (parentName) {
      let parent: (typeof nodes)[number] | null = null
      for (let j = i - 1; j >= 0; j--) {
        const candidate = nodes[j]
        if (
          candidate.symbol.name === parentName &&
          candidate.symbol.line <= node.symbol.line &&
          candidate.symbol.endLine >= node.symbol.endLine
        ) {
          if (!parent || candidate.symbol.endLine - candidate.symbol.line < parent.symbol.endLine - parent.symbol.line) {
            parent = candidate
          }
        }
      }
      if (parent) {
        parent.children.push(node.node)
        continue
      }
    }
    roots.push(node.node)
  }
  return roots
}

const hintListeners = new Set<() => void>()

/**
 * Inlay hint 默认需要按住 ⌘ 才能执行命令；这里是报错行首的只读标注，
 * 直接单击就应该打开行历史，所以自己解一次点击事件。
 */
export function attachBlameClicks(
  editor: monaco.editor.IStandaloneCodeEditor
): monaco.IDisposable {
  return editor.onMouseDown((event) => {
    const target = event.target as unknown as {
      detail?: { injectedText?: { options?: { attachedData?: unknown } } }
    }
    const data = target.detail?.injectedText?.options?.attachedData as
      | { index?: number; item?: { hint?: { label?: unknown } } }
      | undefined
    const label = data?.item?.hint?.label
    if (!Array.isArray(label)) return
    const part = label[data?.index ?? 0] as
      | { command?: { id?: string; arguments?: unknown[] } }
      | undefined
    const command = part?.command
    if (!command || command.id !== 'glance.lineHistory') return
    event.event.preventDefault()
    event.event.stopPropagation()
    openLineHistory(Number((command.arguments ?? [])[0]))
  })
}

function refreshBlameHints(): void {
  for (const listener of hintListeners) listener()
}

/** 行首 Git blame 标注：只对可视范围内请求，滚动到大文件也不吃力。 */
function registerBlameHints(languages: string[]): void {
  monaco.editor.registerCommand('glance.lineHistory', (_accessor, line: number) => {
    openLineHistory(Number(line))
  })
  setBlameHintsRefresher(refreshBlameHints)

  for (const language of [...languages, 'plaintext']) {
    monaco.languages.registerInlayHintsProvider(language, {
      onDidChangeInlayHints: (listener) => {
        hintListeners.add(listener)
        return { dispose: () => hintListeners.delete(listener) }
      },
      provideInlayHints: (model, range) => {
        const hints: monaco.languages.InlayHint[] = []
        const path = toRelative(model.uri.fsPath)
        if (path && path === blamePath() && !model.uri.query.includes('rev=')) {
          for (let line = range.startLineNumber; line <= range.endLineNumber; line += 1) {
            const entry = blameAt(line)
            if (!entry) continue
            hints.push({
              position: { lineNumber: line, column: 1 },
              label: [
                {
                  label: blameLabel(entry),
                  command: {
                    id: 'glance.lineHistory',
                    title: '查看这一行的历史',
                    arguments: [line]
                  }
                }
              ],
              paddingRight: true,
              tooltip: { value: blameMarkdown(entry) }
            })
          }
        }
        return { hints, dispose: () => undefined }
      }
    })
  }
}

function registerProviders(): void {
  const languages = [
    'java',
    'kotlin',
    'groovy',
    'typescript',
    'javascript',
    'vue',
    'svelte',
    'python',
    'go',
    'rust',
    'c',
    'cpp',
    'csharp',
    'sql',
    'xml',
    'markdown'
  ]

  for (const language of languages) {
    monaco.languages.registerDefinitionProvider(language, {
      provideDefinition: async (model, position) => {
        if (model.uri.query.includes('rev=')) return []
        const path = toRelative(model.uri.fsPath)
        if (!path) return []
        const lineText = model.getLineContent(position.lineNumber)
        const before = lineText.slice(0, Math.max(0, position.column - 1))
        const receiver = before.match(/([A-Za-z_$][\w$]*)\s*\.\s*$/)?.[1]
        const word = lineText.slice(
          Math.max(0, position.column - 1 - wordLengthBefore(lineText, position.column)),
          position.column - 1 + wordLengthAfter(lineText, position.column)
        )
        if (!word) return []
        try {
          const locations = await api.symbols.definition({
            file: path,
            line: position.lineNumber,
            column: position.column,
            word,
            lineText,
            receiver
          })
          const target = locations[0]
          if (target) void ensureWorkspaceModel(target.file)
          return locations.map((location) => ({
            uri: monaco.Uri.file(toAbsolute(location.file)),
            range: new monaco.Range(
              location.line,
              location.column,
              Math.max(location.endLine, location.line),
              Math.max(location.endColumn, location.column + 1)
            )
          }))
        } catch {
          return []
        }
      }
    })

    monaco.languages.registerHoverProvider(language, {
      provideHover: async (model, position) => {
        if (model.uri.query.includes('rev=')) return null
        const path = toRelative(model.uri.fsPath)
        if (!path) return null
        const lineText = model.getLineContent(position.lineNumber)
        const word = lineText.slice(
          Math.max(0, position.column - 1 - wordLengthBefore(lineText, position.column)),
          position.column - 1 + wordLengthAfter(lineText, position.column)
        )
        if (!word) return null
        try {
          const result = await api.symbols.hover({
            file: path,
            line: position.lineNumber,
            column: position.column,
            word,
            lineText
          })
          if (!result) return null
          return {
            contents: result.contents.map((value) => ({ value })),
            range: result.range
              ? new monaco.Range(
                  result.range.startLine,
                  result.range.startColumn,
                  result.range.endLine,
                  result.range.endColumn
                )
              : undefined
          }
        } catch {
          return null
        }
      }
    })

    monaco.languages.registerDocumentSymbolProvider(language, {
      provideDocumentSymbols: async (model) => {
        const path = toRelative(model.uri.fsPath)
        if (!path) return []
        try {
          const symbols = await api.symbols.document(path)
          return documentSymbols(symbols)
        } catch {
          return []
        }
      }
    })
  }

  registerBlameHints(languages)

  monaco.editor.registerEditorOpener({
    openCodeEditor: (_source, resource, selection) => {
      const path = toRelative(resource.fsPath)
      if (!path) return false
      let line = 1
      let column = 1
      let endLine: number | undefined
      let endColumn: number | undefined
      const value = selection as unknown as
        | {
            startLineNumber?: number
            startColumn?: number
            endLineNumber?: number
            endColumn?: number
            lineNumber?: number
            column?: number
          }
        | null
      if (value) {
        line = value.startLineNumber ?? value.lineNumber ?? 1
        column = value.startColumn ?? value.column ?? 1
        if (value.endLineNumber && value.endColumn) {
          endLine = value.endLineNumber
          endColumn = value.endColumn
        }
      }
      getOpenLocationHandler()?.(path, line, column, endLine, endColumn)
      return true
    }
  })
}

function wordLengthBefore(line: string, column: number): number {
  let index = Math.max(0, Math.min(line.length, column - 1))
  let length = 0
  while (index > 0 && /[\w$]/.test(line[index - 1])) {
    index--
    length++
  }
  return length
}

function wordLengthAfter(line: string, column: number): number {
  let index = Math.max(0, Math.min(line.length, column - 1))
  let length = 0
  while (index < line.length && /[\w$]/.test(line[index])) {
    index++
    length++
  }
  return length
}

export function editorOptions(
  fontSize: number,
  wordWrap: boolean,
  minimap: boolean
): monaco.editor.IStandaloneEditorConstructionOptions {
  return {
    readOnly: true,
    domReadOnly: false,
    fontFamily: "'JetBrains Mono', 'SF Mono', Menlo, monospace",
    fontSize,
    fontLigatures: true,
    letterSpacing: 0.2,
    lineHeight: Math.round(fontSize * 1.62),
    lineNumbers: 'on',
    lineNumbersMinChars: 3,
    lineDecorationsWidth: 10,
    glyphMargin: false,
    folding: true,
    showFoldingControls: 'mouseover',
    unfoldOnClickAfterEndOfLine: false,
    minimap: {
      enabled: minimap,
      renderCharacters: false,
      maxColumn: 80,
      scale: 1,
      showSlider: 'mouseover',
      side: 'right'
    },
    scrollbar: {
      verticalScrollbarSize: 10,
      horizontalScrollbarSize: 10,
      verticalSliderSize: 6,
      horizontalSliderSize: 6,
      useShadows: false
    },
    overviewRulerLanes: 0,
    hideCursorInOverviewRuler: true,
    renderLineHighlight: 'line',
    renderLineHighlightOnlyWhenFocus: false,
    smoothScrolling: true,
    cursorSmoothCaretAnimation: 'explicit',
    cursorBlinking: 'smooth',
    cursorStyle: 'line',
    cursorWidth: 2,
    scrollBeyondLastLine: false,
    wordWrap: wordWrap ? 'on' : 'off',
    wrappingIndent: 'same',
    renderWhitespace: 'selection',
    renderControlCharacters: false,
    bracketPairColorization: {
      enabled: true,
      independentColorPoolPerBracketType: false
    },
    guides: {
      bracketPairs: 'active',
      indentation: true,
      highlightActiveIndentation: false
    },
    stickyScroll: {
      enabled: true,
      maxLineCount: 3
    },
    padding: {
      top: 14,
      bottom: 24
    },
    automaticLayout: false,
    fixedOverflowWidgets: true,
    contextmenu: true,
    mouseWheelZoom: false,
    quickSuggestions: false,
    suggestOnTriggerCharacters: false,
    wordBasedSuggestions: 'off',
    parameterHints: { enabled: false },
    hover: { enabled: 'on', delay: 180, sticky: true },
    matchBrackets: 'always',
    occurrencesHighlight: 'off',
    selectionHighlight: true,
    colorDecorators: false,
    codeLens: false,
    links: true,
    unicodeHighlight: {
      ambiguousCharacters: false,
      invisibleCharacters: false,
      nonBasicASCII: false
    },
    peekWidgetDefaultFocus: 'tree',
    gotoLocation: {
      multipleDefinitions: 'goto',
      multipleTypeDefinitions: 'goto',
      multipleDeclarations: 'goto',
      multipleImplementations: 'goto',
      multipleReferences: 'goto'
    },
    largeFileOptimizations: true,
    renderValidationDecorations: 'off'
  }
}

export function diffOptions(
  mode: 'split' | 'inline',
  ignoreWhitespace: boolean,
  fontSize: number,
  wordWrap: boolean
): monaco.editor.IStandaloneDiffEditorConstructionOptions {
  return {
    readOnly: true,
    originalEditable: false,
    fontFamily: "'JetBrains Mono', 'SF Mono', Menlo, monospace",
    fontSize,
    fontLigatures: true,
    lineHeight: Math.round(fontSize * 1.62),
    renderSideBySide: mode === 'split',
    useInlineViewWhenSpaceIsLimited: false,
    ignoreTrimWhitespace: ignoreWhitespace,
    renderIndicators: true,
    renderOverviewRuler: false,
    enableSplitViewResizing: true,
    renderMarginRevertIcon: false,
    diffWordWrap: wordWrap ? 'on' : 'off',
    hideUnchangedRegions: {
      enabled: false
    },
    scrollBeyondLastLine: false,
    automaticLayout: true,
    minimap: { enabled: false },
    padding: { top: 12, bottom: 20 },
    scrollbar: {
      verticalScrollbarSize: 10,
      horizontalScrollbarSize: 10,
      useShadows: false
    }
  }
}

export { monaco }

export {
  clearModels,
  getWorkspaceModel,
  invalidateModels,
  pinModel,
  reloadModel,
  unpinModel
} from './models'
