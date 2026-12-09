import { useEffect, useMemo, useState } from 'react'
import { ChevronRight, Copy, GitCommitHorizontal, History, UserRoundCheck } from 'lucide-react'
import type { SymbolInfo } from '@shared/types'
import { api } from '@/lib/api'
import { useEditorStore } from '@/store/editor'
import { useGitStore } from '@/store/git'
import { useUiStore } from '@/store/ui'
import { useWorkspaceStore } from '@/store/workspace'

export function Breadcrumbs() {
  const tabs = useEditorStore((state) => state.tabs)
  const activeTabId = useEditorStore((state) => state.activeTabId)
  const cursorLine = useEditorStore((state) => state.cursor.line)
  const blameEnabled = useEditorStore((state) => state.blameEnabled)
  const toggleBlame = useEditorStore((state) => state.toggleBlame)
  const setReveal = useEditorStore((state) => state.setReveal)
  const showToast = useUiStore((state) => state.showToast)
  const indexPhase = useWorkspaceStore((state) => state.indexStatus.phase)
  const [symbols, setSymbols] = useState<SymbolInfo[]>([])

  const tab = tabs.find((item) => item.id === activeTabId)

  useEffect(() => {
    if (!tab || tab.revision) {
      setSymbols([])
      return
    }
    let canceled = false
    void api.symbols
      .document(tab.path)
      .then((items) => {
        if (!canceled) setSymbols(items)
      })
      .catch(() => {
        if (!canceled) setSymbols([])
      })
    return () => {
      canceled = true
    }
  }, [tab?.path, tab?.revision, indexPhase])

  const pathParts = useMemo(() => (tab ? tab.path.split('/') : []), [tab?.path])
  const symbolTrail = useMemo(() => {
    if (!tab || tab.revision) return []
    return symbols
      .filter(
        (symbol) =>
          symbol.line <= cursorLine &&
          symbol.endLine >= cursorLine &&
          !['field', 'variable', 'constant', 'enumMember', 'heading'].includes(symbol.kind)
      )
      .sort((a, b) => a.depth - b.depth || a.line - b.line)
      .filter((symbol, index, list) => list.findIndex((item) => item.name === symbol.name) === index)
      .slice(-3)
  }, [symbols, cursorLine, tab])

  if (!tab) return null

  const copyPath = async () => {
    try {
      await navigator.clipboard.writeText(tab.path)
      showToast('路径已复制', 'success')
    } catch {
      showToast('复制失败', 'error')
    }
  }

  return (
    <div className="breadcrumbs">
      <div className="crumbs-path">
        {pathParts.map((part, index) => (
          <span key={`${part}-${index}`} className="crumb-path-part">
            {index > 0 ? <ChevronRight size={10} className="crumb-chevron" /> : null}
            <span className={index === pathParts.length - 1 ? 'crumb-file' : ''}>{part}</span>
          </span>
        ))}
        {tab.revision ? (
          <span className="crumb-revision">
            <GitCommitHorizontal size={11} />
            {tab.revision.slice(0, 7)}
          </span>
        ) : null}
      </div>

      <div className="crumbs-symbols">
        {symbolTrail.map((symbol, index) => (
          <span key={symbol.id} className="crumb-symbol-wrap">
            {index > 0 ? <ChevronRight size={10} className="crumb-chevron" /> : null}
            <button
              className="crumb-symbol"
              onClick={() =>
                setReveal(
                  tab.id,
                  symbol.line,
                  symbol.column,
                  symbol.line,
                  symbol.column + symbol.name.length
                )
              }
              title={symbol.signature}
            >
              {symbol.name}
            </button>
          </span>
        ))}
      </div>

      <div className="crumb-actions">
        {!tab.revision ? (
          <>
            <button
              className={`icon-button small ${blameEnabled ? 'active' : ''}`}
              title="显示 Git Blame"
              aria-label="显示 Git Blame"
              onClick={toggleBlame}
            >
              <UserRoundCheck size={13} />
            </button>
            <button
              className="icon-button small"
              title="文件历史"
              aria-label="文件历史"
              onClick={() => {
                void useGitStore.getState().peekHistory(tab.path)
              }}
            >
              <History size={13} />
            </button>
            <button
              className="icon-button small"
              title="复制相对路径"
              aria-label="复制相对路径"
              onClick={() => void copyPath()}
            >
              <Copy size={13} />
            </button>
          </>
        ) : (
          <span className="crumb-readonly">历史版本 · 只读</span>
        )}
      </div>
    </div>
  )
}
