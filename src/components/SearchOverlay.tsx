import { Search, X } from 'lucide-react'
import { SearchPanel } from './SearchPanel'
import { useUiStore } from '@/store/ui'

export function SearchOverlay() {
  const open = useUiStore((state) => state.searchOpen)
  const closeSearch = useUiStore((state) => state.closeSearch)

  if (!open) return null

  return (
    <div className="search-overlay" onMouseDown={closeSearch}>
      <div className="search-overlay-panel" onMouseDown={(event) => event.stopPropagation()}>
        <div className="search-overlay-head">
          <Search size={13} />
          <span className="search-overlay-title">在文件夹中搜索</span>
          <span className="search-overlay-hint">全工作区</span>
          <button className="search-overlay-close" onClick={closeSearch} aria-label="关闭搜索">
            <X size={13} />
          </button>
        </div>
        <SearchPanel />
      </div>
    </div>
  )
}
