import { ChevronDown, Folder, FolderOpen, PanelLeft, Search, ArrowLeft, ArrowRight, Moon, Sun } from 'lucide-react'
import { useEditorStore } from '@/store/editor'
import { useUiStore } from '@/store/ui'
import { useWorkspaceStore } from '@/store/workspace'
import { chooseWorkspaceWithSync, openWorkspaceWithSync } from '@/lib/actions'
import { timeAgo } from '@/lib/format'
import { formatShortcut } from '@/lib/platform'

export function TitleBar() {
  const workspace = useWorkspaceStore((state) => state.workspace)
  const recent = useWorkspaceStore((state) => state.recent)
  const menuOpen = useUiStore((state) => state.workspaceMenuOpen)
  const setMenuOpen = useUiStore((state) => state.setWorkspaceMenuOpen)
  const openPalette = useUiStore((state) => state.openPalette)
  const theme = useUiStore((state) => state.theme)
  const toggleTheme = useUiStore((state) => state.toggleTheme)
  const sidebarOpen = useUiStore((state) => state.sidebarOpen)
  const toggleSidebar = useUiStore((state) => state.toggleSidebar)
  const historyIndex = useEditorStore((state) => state.historyIndex)
  const historyLength = useEditorStore((state) => state.history.length)
  const navigateBack = useEditorStore((state) => state.navigateBack)
  const navigateForward = useEditorStore((state) => state.navigateForward)

  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-left">
        <div className="traffic-space" />
        <button
          className={`workspace-switcher ${menuOpen ? 'open' : ''}`}
          onClick={() => setMenuOpen(!menuOpen)}
          aria-expanded={menuOpen}
          aria-label="切换工作区"
        >
          <Folder size={14} />
          <span className="workspace-name">{workspace?.name ?? 'OnlyLook'}</span>
          <ChevronDown size={12} className="workspace-chevron" />
        </button>
      </div>

      <button className="titlebar-search" onClick={() => openPalette('files')}>
        <Search size={13} />
        <span>搜索文件、符号、命令</span>
        <kbd>{formatShortcut('⌘P')}</kbd>
      </button>

      <div className="titlebar-right">
        <button
          className="titlebar-icon"
          onClick={navigateBack}
          disabled={historyIndex <= 0}
          title={`后退  ${formatShortcut('⌘[')}`}
          aria-label="后退"
        >
          <ArrowLeft size={15} />
        </button>
        <button
          className="titlebar-icon"
          onClick={navigateForward}
          disabled={historyIndex >= historyLength - 1}
          title={`前进  ${formatShortcut('⌘]')}`}
          aria-label="前进"
        >
          <ArrowRight size={15} />
        </button>
        <span className="titlebar-divider" />
        <button
          className="titlebar-icon"
          onClick={toggleTheme}
          title={`切换到${theme === 'dark' ? '日间' : '夜间'}主题  ${formatShortcut('⌘⇧L')}`}
          aria-label="切换日间或夜间主题"
        >
          {theme === 'dark' ? <Sun size={15} /> : <Moon size={15} />}
        </button>
        <button
          className={`titlebar-icon ${sidebarOpen ? 'active' : ''}`}
          onClick={toggleSidebar}
          title={`显示/隐藏侧栏  ${formatShortcut('⌘B')}`}
          aria-label="显示或隐藏侧栏"
        >
          <PanelLeft size={15} />
        </button>
      </div>

      {menuOpen ? (
        <>
          <div className="click-catcher" onMouseDown={() => setMenuOpen(false)} />
          <div className="workspace-popover">
            <div className="workspace-popover-head">
              <span className="eyebrow">Workspace</span>
              <span className="dim">{workspace?.path ?? '尚未打开文件夹'}</span>
            </div>
            <button
              className="workspace-action"
              onClick={() => {
                setMenuOpen(false)
                void chooseWorkspaceWithSync()
              }}
            >
              <FolderOpen size={14} />
              <span>打开文件夹…</span>
              <kbd>{formatShortcut('⌘O')}</kbd>
            </button>
            {recent.length ? (
              <>
                <div className="workspace-popover-label">最近</div>
                {recent.slice(0, 7).map((item) => (
                  <button
                    key={item.path}
                    className={`workspace-recent ${item.path === workspace?.path ? 'current' : ''}`}
                    onClick={() => {
                      setMenuOpen(false)
                      void openWorkspaceWithSync(item.path)
                    }}
                  >
                    <span className="workspace-recent-name">{item.name}</span>
                    <span className="workspace-recent-path">{item.path}</span>
                    <span className="workspace-recent-time">{timeAgo(item.openedAt)}</span>
                  </button>
                ))}
              </>
            ) : null}
          </div>
        </>
      ) : null}
    </header>
  )
}
