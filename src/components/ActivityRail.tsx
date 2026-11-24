import { Database, FolderTree, GitBranch, Keyboard } from 'lucide-react'
import { useUiStore } from '@/store/ui'
import { useGitStore } from '@/store/git'
import { activeFile } from '@/lib/actions'
import { formatShortcut } from '@/lib/platform'

export function ActivityRail() {
  const mode = useUiStore((state) => state.mode)
  const sidebarOpen = useUiStore((state) => state.sidebarOpen)
  const setMode = useUiStore((state) => state.setMode)
  const toggleSidebar = useUiStore((state) => state.toggleSidebar)
  const setShortcutsOpen = useUiStore((state) => state.setShortcutsOpen)
  const ensureRepo = useGitStore((state) => state.ensureRepo)

  const filesActive = mode === 'code' && sidebarOpen
  const gitActive = mode === 'git'

  return (
    <nav className="activity-rail" aria-label="主导航">
      <div className="rail-top">
        <button
          className={`rail-button ${filesActive ? 'active' : ''}`}
          title="文件"
          aria-label="文件"
          onClick={() => {
            setMode('code')
            if (!sidebarOpen) toggleSidebar()
          }}
        >
          <FolderTree size={19} strokeWidth={1.6} />
        </button>
        <button
          className={`rail-button ${gitActive ? 'active' : ''}`}
          title={`Git  ${formatShortcut('⌘⇧G')}`}
          aria-label="Git"
          onClick={() => {
            setMode('git')
            ensureRepo(activeFile()?.path ?? null)
          }}
        >
          <GitBranch size={19} strokeWidth={1.6} />
        </button>
        <button
          className={`rail-button ${mode === 'db' ? 'active' : ''}`}
          title={`数据库  ${formatShortcut('⌘⇧D')}`}
          aria-label="数据库"
          onClick={() => setMode('db')}
        >
          <Database size={19} strokeWidth={1.6} />
        </button>
      </div>
      <div className="rail-bottom">
        <button
          className="rail-button"
          title={`键盘快捷键  ${formatShortcut('⌘/')}`}
          aria-label="键盘快捷键"
          onClick={() => setShortcutsOpen(true)}
        >
          <Keyboard size={18} strokeWidth={1.6} />
        </button>
      </div>
    </nav>
  )
}
