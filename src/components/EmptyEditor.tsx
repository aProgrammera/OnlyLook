import { ArrowRight, FileSearch, Search, Sparkles } from 'lucide-react'
import { FileIcon } from './FileIcon'
import { useEditorStore } from '@/store/editor'
import { useUiStore } from '@/store/ui'
import { basename } from '@/lib/path'
import { formatShortcut } from '@/lib/platform'

export function EmptyEditor() {
  const recentFiles = useEditorStore((state) => state.recentFiles)
  const openFile = useEditorStore((state) => state.openFile)
  const openPalette = useUiStore((state) => state.openPalette)
  const openSearch = useUiStore((state) => state.openSearch)

  return (
    <div className="empty-editor">
      <div className="empty-editor-inner">
        <div className="empty-mark" aria-hidden="true">
          <span />
        </div>
        <h2>没有打开的文件</h2>
        <p>从一个文件开始，剩下的交给键盘。</p>
        <div className="empty-actions">
          <button onClick={() => openPalette('files')}>
            <FileSearch size={15} />
            快速打开文件
            <kbd>{formatShortcut('⌘P')}</kbd>
          </button>
          <button onClick={() => openPalette('workspace')}>
            <Sparkles size={15} />
            工作区符号
            <kbd>{formatShortcut('⌘T')}</kbd>
          </button>
          <button onClick={() => openSearch()}>
            <Search size={15} />
            在文件夹中搜索
            <kbd>{formatShortcut('⌘⇧F')}</kbd>
          </button>
        </div>
        {recentFiles.length ? (
          <div className="empty-recent">
            <div className="empty-recent-head">最近打开</div>
            {recentFiles.slice(0, 6).map((path) => (
              <button key={path} className="empty-recent-item" onClick={() => openFile(path, { pin: true })}>
                <FileIcon name={path} />
                <span className="truncate">{basename(path)}</span>
                <span className="dim truncate">{path}</span>
                <ArrowRight size={12} />
              </button>
            ))}
          </div>
        ) : null}
      </div>
    </div>
  )
}
