import { ArrowRight, FolderOpen } from 'lucide-react'
import { chooseWorkspaceWithSync, openWorkspaceWithSync } from '@/lib/actions'
import { timeAgo } from '@/lib/format'
import { formatShortcut } from '@/lib/platform'
import { useWorkspaceStore } from '@/store/workspace'

export function Welcome() {
  const recent = useWorkspaceStore((state) => state.recent)
  return (
    <div className="welcome">
      <div className="welcome-glow" />
      <div className="welcome-inner">
        <div className="welcome-mark" aria-hidden="true">
          <span />
        </div>
        <h1 className="welcome-title">OnlyLook</h1>
        <p className="welcome-subtitle">看代码，看历史，看数据。</p>

        <div className="welcome-actions">
          <button className="primary-button" onClick={() => void chooseWorkspaceWithSync()}>
            <FolderOpen size={15} />
            打开文件夹
            <kbd>{formatShortcut('⌘O')}</kbd>
          </button>
          <span className="welcome-drop">也可以把文件夹拖进窗口</span>
        </div>

        {recent.length ? (
          <div className="welcome-recent">
            <div className="welcome-recent-head">
              <span>最近打开</span>
              <span className="dim">Recent</span>
            </div>
            {recent.slice(0, 5).map((item) => (
              <button
                key={item.path}
                className="welcome-recent-item"
                onClick={() => void openWorkspaceWithSync(item.path)}
              >
                <span className="welcome-recent-main">
                  <span className="welcome-recent-name">{item.name}</span>
                  <span className="welcome-recent-path">{item.path}</span>
                </span>
                <span className="welcome-recent-time">{timeAgo(item.openedAt)}</span>
                <ArrowRight size={13} className="welcome-recent-arrow" />
              </button>
            ))}
          </div>
        ) : null}

        <div className="welcome-hints">
          <span>
            <kbd>{formatShortcut('⌘P')}</kbd> 快速打开
          </span>
          <span>
            <kbd>F12</kbd> 转到定义
          </span>
          <span>
            <kbd>{formatShortcut('⌘E')}</kbd> 最近文件
          </span>
          <span>
            <kbd>{formatShortcut('⌘⇧G')}</kbd> Git 视图
          </span>
        </div>
      </div>
    </div>
  )
}
