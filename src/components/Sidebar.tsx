import { useState } from 'react'
import { ChevronsUp, RefreshCw } from 'lucide-react'
import { FileTree } from './FileTree'
import { Resizer } from './Resizer'
import { useUiStore } from '@/store/ui'
import { useWorkspaceStore } from '@/store/workspace'

export function Sidebar() {
  const width = useUiStore((state) => state.sidebarWidth)
  const setWidth = useUiStore((state) => state.setSidebarWidth)
  const workspace = useWorkspaceStore((state) => state.workspace)
  const [treeKey, setTreeKey] = useState(0)

  const refresh = () => {
    useWorkspaceStore.setState((state) => ({ treeVersion: state.treeVersion + 1 }))
  }

  return (
    <aside className="sidebar" style={{ width }}>
      <div className="sidebar-header">
        <div className="sidebar-title">
          <span>文件</span>
          {workspace ? <span className="sidebar-subtitle">{workspace.name}</span> : null}
        </div>
        <div className="sidebar-actions">
          <button
            className="icon-button small"
            title="刷新文件"
            aria-label="刷新文件"
            onClick={refresh}
          >
            <RefreshCw size={12.5} />
          </button>
          <button
            className="icon-button small"
            title="全部折叠"
            aria-label="全部折叠"
            onClick={() => setTreeKey((value) => value + 1)}
          >
            <ChevronsUp size={13} />
          </button>
        </div>
      </div>
      <div className="sidebar-body">
        <FileTree key={`${workspace?.path ?? 'none'}:${treeKey}`} />
      </div>
      <Resizer orientation="vertical" onDrag={(delta) => setWidth(width + delta)} />
    </aside>
  )
}
