import { useEffect, useMemo, useRef, useState } from 'react'
import {
  Box,
  Braces,
  Clock,
  Code2,
  Command,
  CornerDownLeft,
  FileCode2,
  FolderOpen,
  GitBranch,
  Hash,
  Search,
  Variable
} from 'lucide-react'
import type { SymbolInfo } from '@shared/types'
import { api } from '@/lib/api'
import { availableCommands } from '@/lib/commands'
import { formatShortcut } from '@/lib/platform'
import { executeCommand } from '@/lib/executeCommand'
import { rankFuzzy, rankPaths } from '@shared/fuzzy'
import { FileIcon } from './FileIcon'
import { Spinner } from './Spinner'
import { useEditorStore } from '@/store/editor'
import { useUiStore, type PaletteMode } from '@/store/ui'
import { useWorkspaceStore } from '@/store/workspace'

function Highlighted({ text, positions }: { text: string; positions: number[] }) {
  if (!positions.length) return <>{text}</>
  const set = new Set(positions)
  return (
    <>
      {Array.from(text).map((char, index) =>
        set.has(index) ? (
          <mark key={index} className="palette-match">
            {char}
          </mark>
        ) : (
          <span key={index}>{char}</span>
        )
      )}
    </>
  )
}

function kindIcon(kind: string) {
  if (kind === 'class' || kind === 'interface' || kind === 'record' || kind === 'component') {
    return <Box size={13} />
  }
  if (kind === 'method' || kind === 'function' || kind === 'constructor' || kind === 'procedure') {
    return <Code2 size={13} />
  }
  if (kind === 'field' || kind === 'property' || kind === 'variable' || kind === 'constant') {
    return <Variable size={13} />
  }
  if (kind === 'enum' || kind === 'enumMember') return <Hash size={13} />
  if (kind === 'statement' || kind === 'table' || kind === 'view') return <Braces size={13} />
  return <FileCode2 size={13} />
}

function modeFromQuery(query: string): PaletteMode | null {
  if (query.startsWith('>')) return 'commands'
  if (query.startsWith('@')) return 'symbols'
  if (query.startsWith('#')) return 'workspace'
  if (query.startsWith(':')) return 'line'
  return null
}

const MODE_LABEL: Record<PaletteMode, string> = {
  files: '文件',
  recent: '最近',
  commands: '命令',
  symbols: '文件符号',
  workspace: '工作区符号',
  line: '转到行'
}

const MODE_PLACEHOLDER: Record<PaletteMode, string> = {
  files: '输入文件名或路径…',
  recent: '过滤最近打开的文件…',
  commands: '输入命令…',
  symbols: '输入类、方法或符号名…',
  workspace: '搜索整个工作区的符号…',
  line: '输入行号…'
}

export function CommandPalette() {
  const open = useUiStore((state) => state.paletteOpen)
  const paletteMode = useUiStore((state) => state.paletteMode)
  const query = useUiStore((state) => state.paletteQuery)
  const setQuery = useUiStore((state) => state.setPaletteQuery)
  const close = useUiStore((state) => state.closePalette)
  const fileList = useWorkspaceStore((state) => state.fileList)
  const fileListLoaded = useWorkspaceStore((state) => state.fileListLoaded)
  const loadFiles = useWorkspaceStore((state) => state.loadFiles)
  const workspace = useWorkspaceStore((state) => state.workspace)
  const tabs = useEditorStore((state) => state.tabs)
  const activeTabId = useEditorStore((state) => state.activeTabId)
  const recentFiles = useEditorStore((state) => state.recentFiles)
  const openFile = useEditorStore((state) => state.openFile)
  const setReveal = useEditorStore((state) => state.setReveal)
  const inputRef = useRef<HTMLInputElement>(null)
  const [selected, setSelected] = useState(0)
  const [docSymbols, setDocSymbols] = useState<SymbolInfo[]>([])
  const [workspaceSymbols, setWorkspaceSymbols] = useState<SymbolInfo[]>([])
  const [loadingSymbols, setLoadingSymbols] = useState(false)

  const prefixMode = modeFromQuery(query)
  const mode = prefixMode ?? paletteMode
  const term = prefixMode ? query.slice(1).trimStart() : query
  const tab = tabs.find((item) => item.id === activeTabId)

  useEffect(() => {
    if (!open) return
    setSelected(0)
    const timer = setTimeout(() => {
      inputRef.current?.focus()
      inputRef.current?.select()
    }, 10)
    return () => clearTimeout(timer)
  }, [open, mode])

  useEffect(() => {
    setSelected(0)
  }, [term, mode])

  useEffect(() => {
    // 文件清单按需加载：启动时不再遍历整个工作区。
    if (!open || mode !== 'files' || fileListLoaded) return
    void loadFiles()
  }, [open, mode, fileListLoaded, loadFiles])

  useEffect(() => {
    if (!open || mode !== 'symbols' || !tab || tab.revision) {
      setDocSymbols([])
      return
    }
    let canceled = false
    void api.symbols
      .document(tab.path)
      .then((symbols) => {
        if (!canceled) setDocSymbols(symbols)
      })
      .catch(() => {
        if (!canceled) setDocSymbols([])
      })
    return () => {
      canceled = true
    }
  }, [open, mode, tab?.path, tab?.revision])

  useEffect(() => {
    if (!open || mode !== 'workspace' || !term.trim()) {
      setWorkspaceSymbols([])
      setLoadingSymbols(false)
      return
    }
    let canceled = false
    setLoadingSymbols(true)
    const timer = setTimeout(() => {
      void api.symbols
        .workspace(term, 120)
        .then((symbols) => {
          if (!canceled) {
            setWorkspaceSymbols(symbols)
            setLoadingSymbols(false)
          }
        })
        .catch(() => {
          if (!canceled) {
            setWorkspaceSymbols([])
            setLoadingSymbols(false)
          }
        })
    }, 110)
    return () => {
      canceled = true
      clearTimeout(timer)
    }
  }, [open, mode, term])

  const commands = useMemo(() => {
    const list = availableCommands({
      hasWorkspace: Boolean(workspace),
      hasFile: Boolean(tab)
    })
    if (!term.trim()) return list
    return rankFuzzy(term, list, (command) => `${command.title} ${command.category} ${command.keywords ?? ''}`, 80).map(
      (item) => item.item
    )
  }, [term, workspace, tab])

  const recentItems = useMemo(() => {
    const source = fileListLoaded
      ? recentFiles.filter((path) => fileList.includes(path))
      : recentFiles
    if (!term.trim()) {
      return source.map((path) => ({ item: path, positions: [] as number[] }))
    }
    return rankPaths(term, source, (path) => path, 40).map(({ item, positions }) => ({
      item,
      positions
    }))
  }, [term, recentFiles, fileList, fileListLoaded])

  const files = useMemo(() => {
    if (!term.trim()) {
      const recent = recentFiles.filter((path) => fileList.includes(path))
      const rest = fileList.filter((path) => !recent.includes(path))
      return [...recent, ...rest].slice(0, 200).map((path) => ({ item: path, positions: [] as number[] }))
    }
    return rankPaths(term, fileList, (path) => path, 200).map(({ item, positions }) => ({
      item,
      positions
    }))
  }, [term, fileList, recentFiles])

  const symbols = useMemo(() => {
    if (!term.trim()) return docSymbols
    return rankFuzzy(
      term,
      docSymbols,
      (symbol) => `${symbol.name} ${symbol.container ?? ''} ${symbol.kind}`,
      120
    ).map(({ item }) => item)
  }, [term, docSymbols])

  const lineNumber = Number.parseInt(term, 10)
  const lineValid = Number.isFinite(lineNumber) && lineNumber > 0

  const shownFiles = mode === 'recent' ? recentItems : files

  const count =
    mode === 'files' || mode === 'recent'
      ? shownFiles.length
      : mode === 'commands'
        ? commands.length
        : mode === 'symbols'
          ? symbols.length
          : mode === 'workspace'
            ? workspaceSymbols.length
            : lineValid
              ? 1
              : 0

  const activate = (index: number): void => {
    if (mode === 'files' || mode === 'recent') {
      const item = shownFiles[index]
      if (!item) return
      openFile(item.item, { pin: true })
      close()
      return
    }
    if (mode === 'commands') {
      const item = commands[index]
      if (!item) return
      close()
      executeCommand(item.id)
      return
    }
    if (mode === 'symbols') {
      const item = symbols[index]
      if (!item || !tab) return
      openFile(tab.path, {
        line: item.line,
        column: item.column,
        endLine: item.line,
        endColumn: item.column + item.name.length,
        pin: true,
        revision: tab.revision,
        repoRoot: tab.repoRoot,
        repoPath: tab.repoPath
      })
      close()
      return
    }
    if (mode === 'workspace') {
      const item = workspaceSymbols[index]
      if (!item) return
      openFile(item.file, {
        line: item.line,
        column: item.column,
        endLine: item.line,
        endColumn: item.column + item.name.length,
        pin: true
      })
      close()
      return
    }
    if (mode === 'line' && lineValid && tab) {
      setReveal(tab.id, lineNumber, 1)
      close()
    }
  }

  if (!open) return null

  return (
    <div className="overlay-backdrop palette-backdrop" onMouseDown={close}>
      <div className="command-palette" onMouseDown={(event) => event.stopPropagation()}>
        <div className="palette-input-row">
          <span className="palette-mode-icon">
            {mode === 'files' || mode === 'recent' ? (
              mode === 'recent' ? <Clock size={15} /> : <Search size={15} />
            ) : mode === 'commands' ? (
              <Command size={15} />
            ) : mode === 'symbols' ? (
              <Braces size={15} />
            ) : mode === 'workspace' ? (
              <Box size={15} />
            ) : (
              <Hash size={15} />
            )}
          </span>
          <span className="palette-mode">{MODE_LABEL[mode]}</span>
          <input
            ref={inputRef}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'ArrowDown') {
                event.preventDefault()
                setSelected((value) => (count ? (value + 1) % count : 0))
              } else if (event.key === 'ArrowUp') {
                event.preventDefault()
                setSelected((value) => (count ? (value - 1 + count) % count : 0))
              } else if (event.key === 'Enter') {
                event.preventDefault()
                activate(selected)
              } else if (event.key === 'Escape') {
                event.preventDefault()
                close()
              }
            }}
            placeholder={MODE_PLACEHOLDER[mode]}
            spellCheck={false}
            aria-label="命令面板输入"
          />
          {loadingSymbols ? <Spinner size={13} /> : null}
          <kbd>esc</kbd>
        </div>

        <div className="palette-results">
          {mode === 'files' || mode === 'recent' ? (
            shownFiles.length ? (
              shownFiles.map((file, index) => (
                <button
                  key={file.item}
                  className={`palette-item ${index === selected ? 'selected' : ''}`}
                  onMouseMove={() => setSelected(index)}
                  onClick={() => activate(index)}
                >
                  <FileIcon name={file.item} size={13} />
                  <span className="palette-file-path">
                    <Highlighted text={file.item} positions={file.positions} />
                  </span>
                  {recentFiles.includes(file.item) && !term ? (
                    <span className="palette-recent">最近</span>
                  ) : null}
                </button>
              ))
            ) : (
              <div className="palette-empty">
                {mode === 'recent'
                  ? '还没有最近打开的文件'
                  : workspace
                    ? '没有匹配的文件'
                    : '请先打开一个文件夹'}
              </div>
            )
          ) : null}

          {mode === 'commands' ? (
            commands.length ? (
              commands.map((command, index) => (
                <button
                  key={command.id}
                  className={`palette-item ${index === selected ? 'selected' : ''}`}
                  onMouseMove={() => setSelected(index)}
                  onClick={() => activate(index)}
                >
                  <span className="palette-command-icon">
                    {command.category === 'Git' ? (
                      <GitBranch size={13} />
                    ) : command.id.includes('folder') ? (
                      <FolderOpen size={13} />
                    ) : (
                      <Command size={13} />
                    )}
                  </span>
                  <span className="palette-command-title">{command.title}</span>
                  <span className="palette-command-category">{command.category}</span>
                  {command.shortcut ? <kbd>{formatShortcut(command.shortcut)}</kbd> : null}
                </button>
              ))
            ) : (
              <div className="palette-empty">没有匹配的命令</div>
            )
          ) : null}

          {mode === 'symbols' ? (
            symbols.length ? (
              symbols.map((symbol, index) => (
                <button
                  key={symbol.id}
                  className={`palette-item ${index === selected ? 'selected' : ''}`}
                  onMouseMove={() => setSelected(index)}
                  onClick={() => activate(index)}
                >
                  <span className="palette-symbol-icon">{kindIcon(symbol.kind)}</span>
                  <span className="palette-symbol-name">{symbol.name}</span>
                  <span className="palette-symbol-container">
                    {symbol.container ?? symbol.kind}
                  </span>
                  <span className="palette-symbol-line">{symbol.line}</span>
                </button>
              ))
            ) : (
              <div className="palette-empty">
                {tab ? (tab.revision ? '历史版本没有符号' : '没有匹配的符号') : '请先打开一个文件'}
              </div>
            )
          ) : null}

          {mode === 'workspace' ? (
            workspaceSymbols.length ? (
              workspaceSymbols.map((symbol, index) => (
                <button
                  key={symbol.id}
                  className={`palette-item ${index === selected ? 'selected' : ''}`}
                  onMouseMove={() => setSelected(index)}
                  onClick={() => activate(index)}
                >
                  <span className="palette-symbol-icon">{kindIcon(symbol.kind)}</span>
                  <span className="palette-symbol-name">{symbol.name}</span>
                  <span className="palette-symbol-container">
                    {symbol.container ?? symbol.kind}
                  </span>
                  <span className="palette-symbol-file">{symbol.file}</span>
                  <span className="palette-symbol-line">{symbol.line}</span>
                </button>
              ))
            ) : (
              <div className="palette-empty">
                {loadingSymbols ? '正在搜索符号…' : term ? '没有匹配的符号' : '输入符号名开始搜索'}
              </div>
            )
          ) : null}

          {mode === 'line' ? (
            lineValid ? (
              <button
                className={`palette-item ${selected === 0 ? 'selected' : ''}`}
                onClick={() => activate(0)}
              >
                <CornerDownLeft size={13} />
                <span>转到第 {lineNumber} 行</span>
                {tab ? <span className="palette-symbol-file">{tab.path}</span> : null}
              </button>
            ) : (
              <div className="palette-empty">输入行号，例如 42</div>
            )
          ) : null}
        </div>

        <div className="palette-footer">
          <span>
            <kbd>↑</kbd>
            <kbd>↓</kbd> 选择
          </span>
          <span>
            <kbd>↵</kbd> 打开
          </span>
          <span className="palette-footer-spacer" />
          <span className="dim">
            <code>&gt;</code> 命令 · <code>@</code> 符号 · <code>#</code> 工作区 ·{' '}
            <code>:</code> 行
          </span>
        </div>
      </div>
    </div>
  )
}
