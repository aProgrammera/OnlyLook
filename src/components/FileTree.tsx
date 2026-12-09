import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode
} from 'react'
import { ChevronRight, Folder, FolderOpen, Loader2 } from 'lucide-react'
import type { DirEntry, GitStatusFile } from '@shared/types'
import { api } from '@/lib/api'
import { FileIcon } from './FileIcon'
import { useEditorStore } from '@/store/editor'
import { useGitStore } from '@/store/git'
import { useUiStore } from '@/store/ui'
import { useWorkspaceStore } from '@/store/workspace'
import { absoluteForClipboard, workspacePathForRepoFile } from '@/lib/path'
import { revealLabel } from '@/lib/platform'

const STATUS_COLORS: Record<string, string> = {
  A: 'var(--green)',
  M: 'var(--yellow)',
  D: 'var(--red)',
  R: 'var(--blue-strong)',
  C: 'var(--blue-strong)',
  U: 'var(--teal)',
  '!': 'var(--red-strong)',
  T: 'var(--purple)'
}

interface TreeRowProps {
  entry: DirEntry
  depth: number
  expanded: boolean
  active: boolean
  statusLetter: string | undefined
  hasChanges: boolean
  onOpen: (entry: DirEntry, pin: boolean) => void
  onToggle: (path: string) => void
  onPin: (entry: DirEntry) => void
  onMenu: (event: MouseEvent, entry: DirEntry) => void
}

// 只接收原始值和稳定的回调，状态刷新时没有变化的行不会重新渲染。
const TreeRow = memo(function TreeRow({
  entry,
  depth,
  expanded,
  active,
  statusLetter,
  hasChanges,
  onOpen,
  onToggle,
  onPin,
  onMenu
}: TreeRowProps) {
  return (
    <div
      role="treeitem"
      aria-expanded={entry.isDir ? expanded : undefined}
      aria-selected={active}
      tabIndex={0}
      data-tree-row
      className={`tree-row ${active ? 'active' : ''}`}
      style={{ paddingLeft: 8 + depth * 12 }}
      onClick={() => onOpen(entry, false)}
      onDoubleClick={() => {
        if (!entry.isDir) onPin(entry)
      }}
      onContextMenu={(event) => onMenu(event, entry)}
      onKeyDown={(event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault()
          onOpen(entry, true)
        } else if (event.key === 'ArrowRight' && entry.isDir) {
          if (!expanded) onToggle(entry.path)
        } else if (event.key === 'ArrowLeft' && entry.isDir) {
          if (expanded) onToggle(entry.path)
        } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
          event.preventDefault()
          const rows = Array.from(document.querySelectorAll<HTMLElement>('[data-tree-row]'))
          const index = rows.indexOf(event.currentTarget)
          const next = rows[index + (event.key === 'ArrowDown' ? 1 : -1)]
          next?.focus()
        }
      }}
    >
      <span className={`tree-chevron ${entry.isDir ? '' : 'hidden'}`}>
        <ChevronRight size={12} className={expanded ? 'rotated' : ''} />
      </span>
      {entry.isDir ? (
        <span className="tree-folder-icon">
          {expanded ? <FolderOpen size={14} /> : <Folder size={14} />}
        </span>
      ) : (
        <FileIcon name={entry.name} />
      )}
      <span className={`tree-name ${entry.isDir ? 'dir' : ''}`}>{entry.name}</span>
      {entry.isDir && hasChanges ? <span className="tree-dot" /> : null}
      {!entry.isDir && statusLetter ? (
        <span className="tree-status" style={{ color: STATUS_COLORS[statusLetter] ?? 'var(--text-2)' }}>
          {statusLetter}
        </span>
      ) : null}
      {entry.symlink ? <span className="tree-symlink">↗</span> : null}
    </div>
  )
})

export function FileTree() {
  const workspace = useWorkspaceStore((state) => state.workspace)
  const repos = useWorkspaceStore((state) => state.repos)
  const statuses = useWorkspaceStore((state) => state.statuses)
  const treeVersion = useWorkspaceStore((state) => state.treeVersion)
  const activePath = useEditorStore((state) => {
    const tab = state.tabs.find((item) => item.id === state.activeTabId)
    return tab?.path ?? null
  })
  const openFile = useEditorStore((state) => state.openFile)
  const pinTab = useEditorStore((state) => state.pinTab)
  const openContextMenu = useUiStore((state) => state.openContextMenu)
  const showToast = useUiStore((state) => state.showToast)

  const [children, setChildren] = useState<Record<string, DirEntry[]>>({})
  const [expanded, setExpanded] = useState<Set<string>>(new Set(['']))
  const [loading, setLoading] = useState<Set<string>>(new Set())
  const [rootLoading, setRootLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const generation = useRef(0)
  const inflightDirs = useRef(new Map<string, Promise<DirEntry[]>>())
  const revealedPath = useRef<string | null>(null)
  const expandedRef = useRef(expanded)
  expandedRef.current = expanded

  useEffect(() => {
    generation.current++
  }, [workspace?.path])

  const statusMap = useMemo(() => {
    const map = new Map<string, string>()
    const dirs = new Set<string>()
    for (const repo of repos) {
      const status = statuses[repo.root]
      if (!status) continue
      const add = (file: GitStatusFile) => {
        const workspacePath = workspacePathForRepoFile(repo, file.path)
        if (!workspacePath) return
        map.set(workspacePath, file.status)
        const parts = workspacePath.split('/')
        for (let i = 1; i < parts.length; i++) dirs.add(parts.slice(0, i).join('/'))
      }
      status.untracked.forEach(add)
      status.unstaged.forEach(add)
      status.staged.forEach(add)
      status.conflicted.forEach(add)
    }
    return { files: map, dirs }
  }, [repos, statuses])

  const loadDir = useCallback((path: string): Promise<DirEntry[]> => {
    // 同一目录的并发请求（挂载、刷新、展开）合并成一次 IPC。
    const inflight = inflightDirs.current.get(path)
    if (inflight) return inflight
    const current = generation.current
    setLoading((state) => new Set(state).add(path))
    const task = api.workspace
      .listDir(path)
      .then((entries) => {
        if (current === generation.current) {
          setChildren((state) => ({ ...state, [path]: entries }))
          setError(null)
        }
        return entries
      })
      .catch((loadError) => {
        if (current === generation.current) {
          setError(loadError instanceof Error ? loadError.message : String(loadError))
        }
        return []
      })
      .finally(() => {
        // 切换工作区时清空了 inflightDirs；旧请求晚到不能删掉新工作区的同名请求。
        if (inflightDirs.current.get(path) === task) inflightDirs.current.delete(path)
        if (current !== generation.current) return
        setLoading((state) => {
          const next = new Set(state)
          next.delete(path)
          return next
        })
      })
    inflightDirs.current.set(path, task)
    return task
  }, [])

  useEffect(() => {
    inflightDirs.current.clear()
    setChildren({})
    setExpanded(new Set(['']))
    setLoading(new Set())
    setRootLoading(true)
    void loadDir('').finally(() => setRootLoading(false))
  }, [workspace?.path])

  useEffect(() => {
    if (!workspace) return
    const dirs = ['', ...expanded]
    for (const dir of dirs) void loadDir(dir)
  }, [treeVersion])

  useEffect(() => {
    if (!activePath) return
    const parts = activePath.split('/')
    parts.pop()
    let prefix = ''
    for (const part of parts) {
      prefix = prefix ? `${prefix}/${part}` : part
      if (!expanded.has(prefix)) {
        setExpanded((state) => new Set(state).add(prefix))
        void loadDir(prefix)
      }
    }
  }, [activePath])

  useEffect(() => {
    if (!activePath) {
      revealedPath.current = null
      return
    }
    if (revealedPath.current === activePath) return
    const row = document.querySelector<HTMLElement>('.file-tree .tree-row.active')
    if (!row) return
    revealedPath.current = activePath
    row.scrollIntoView({ block: 'nearest' })
  }, [activePath, children, expanded])

  const toggleDir = useCallback((path: string) => {
    if (expandedRef.current.has(path)) {
      setExpanded((state) => {
        const next = new Set(state)
        next.delete(path)
        return next
      })
    } else {
      setExpanded((state) => new Set(state).add(path))
      // 目录折叠期间可能被外部改动，展开时重新读盘，不复用旧快照。
      void loadDir(path)
    }
  }, [loadDir])

  const openEntry = useCallback(
    (entry: DirEntry, pin: boolean) => {
      if (entry.isDir) {
        toggleDir(entry.path)
      } else {
        openFile(entry.path, pin ? { pin: true } : { preview: true })
      }
    },
    [toggleDir, openFile]
  )

  const pinEntry = useCallback(
    (entry: DirEntry) => {
      openFile(entry.path, { pin: true })
      pinTab(entry.path)
    },
    [openFile, pinTab]
  )

  const copyPath = useCallback(
    async (path: string, message = '路径已复制') => {
      try {
        await navigator.clipboard.writeText(path)
        showToast(message, 'success')
      } catch {
        showToast('复制失败', 'error')
      }
    },
    [showToast]
  )

  const openMenu = useCallback(
    (event: MouseEvent, entry: DirEntry) => {
      event.preventDefault()
      event.stopPropagation()
      openContextMenu(event.clientX, event.clientY, [
        {
          label: entry.isDir
            ? expandedRef.current.has(entry.path)
              ? '折叠文件夹'
              : '展开文件夹'
            : '打开文件',
          action: () => openEntry(entry, true)
        },
        ...(entry.isDir
          ? []
          : [
              {
                label: '打开并固定',
                action: () => openFile(entry.path, { pin: true })
              }
            ]),
        { separator: true },
        { label: revealLabel, action: () => void api.workspace.reveal(entry.path) },
        { label: '复制相对路径', action: () => void copyPath(entry.path) },
        {
          label: '复制绝对路径',
          action: () => void copyPath(absoluteForClipboard(entry.path), '绝对路径已复制')
        },
        ...(entry.isDir
          ? []
          : [
              { separator: true },
              {
                label: '文件历史',
                action: () => {
                  void useGitStore.getState().peekHistory(entry.path)
                }
              }
            ])
      ])
    },
    [openContextMenu, openEntry, openFile, copyPath]
  )

  const renderEntries = (path: string, depth: number): ReactNode => {
    const entries = children[path]
    if (!entries) {
      if (loading.has(path)) {
        return (
          <div className="tree-loading" style={{ paddingLeft: 12 + depth * 12 }}>
            <Loader2 size={12} className="spin" />
            加载中…
          </div>
        )
      }
      return null
    }
    return entries.map((entry) => {
      const isExpanded = expanded.has(entry.path)
      return (
        <div key={entry.path}>
          <TreeRow
            entry={entry}
            depth={depth}
            expanded={isExpanded}
            active={!entry.isDir && entry.path === activePath}
            statusLetter={statusMap.files.get(entry.path)}
            hasChanges={entry.isDir && statusMap.dirs.has(entry.path)}
            onOpen={openEntry}
            onToggle={toggleDir}
            onPin={pinEntry}
            onMenu={openMenu}
          />
          {entry.isDir && isExpanded ? renderEntries(entry.path, depth + 1) : null}
        </div>
      )
    })
  }

  if (!workspace) {
    return <div className="sidebar-empty">尚未打开文件夹</div>
  }

  return (
    <div className="file-tree" role="tree" aria-label="文件">
      {rootLoading && !children[''] ? (
        <div className="tree-loading">
          <Loader2 size={12} className="spin" />
          读取文件…
        </div>
      ) : null}
      {error ? <div className="sidebar-error">{error}</div> : null}
      {renderEntries('', 0)}
      {children[''] && !children[''].length ? (
        <div className="sidebar-empty">这个文件夹是空的</div>
      ) : null}
    </div>
  )
}
