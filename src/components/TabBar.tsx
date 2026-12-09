import { useEffect, useRef } from 'react'
import { X } from 'lucide-react'
import { FileIcon } from './FileIcon'
import { useEditorStore } from '@/store/editor'
import { useUiStore } from '@/store/ui'
import { useGitStore } from '@/store/git'
import { api } from '@/lib/api'
import { absoluteForClipboard, basename } from '@/lib/path'
import { formatShortcut, revealLabel } from '@/lib/platform'

export function TabBar() {
  const tabs = useEditorStore((state) => state.tabs)
  const activeTabId = useEditorStore((state) => state.activeTabId)
  const previewTabId = useEditorStore((state) => state.previewTabId)
  const activateTab = useEditorStore((state) => state.activateTab)
  const closeTab = useEditorStore((state) => state.closeTab)
  const closeOtherTabs = useEditorStore((state) => state.closeOtherTabs)
  const closeAllTabs = useEditorStore((state) => state.closeAllTabs)
  const pinTab = useEditorStore((state) => state.pinTab)
  const reorderTab = useEditorStore((state) => state.reorderTab)
  const openContextMenu = useUiStore((state) => state.openContextMenu)
  const showToast = useUiStore((state) => state.showToast)
  const scrollRef = useRef<HTMLDivElement>(null)
  const dragIndex = useRef<number | null>(null)

  useEffect(() => {
    const active = scrollRef.current?.querySelector<HTMLElement>('.tab.active')
    active?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [activeTabId])

  if (!tabs.length) return null

  const copyPath = async (path: string, message = '路径已复制') => {
    try {
      await navigator.clipboard.writeText(path)
      showToast(message, 'success')
    } catch {
      showToast('复制失败', 'error')
    }
  }

  return (
    <div className="tabbar">
      <div
        className="tabbar-scroll"
        ref={scrollRef}
        onWheel={(event) => {
          if (Math.abs(event.deltaY) > Math.abs(event.deltaX)) {
            event.currentTarget.scrollLeft += event.deltaY
          }
        }}
      >
        {tabs.map((tab, index) => {
          const active = tab.id === activeTabId
          const preview = tab.id === previewTabId && !tab.pinned
          return (
            <div
              key={tab.id}
              className={`tab ${active ? 'active' : ''} ${preview ? 'preview' : ''}`}
              draggable
              onDragStart={(event) => {
                dragIndex.current = index
                event.dataTransfer.effectAllowed = 'move'
              }}
              onDragOver={(event) => event.preventDefault()}
              onDrop={(event) => {
                event.preventDefault()
                if (dragIndex.current !== null) reorderTab(dragIndex.current, index)
                dragIndex.current = null
              }}
              onClick={() => activateTab(tab.id)}
              onDoubleClick={() => pinTab(tab.id)}
              onAuxClick={(event) => {
                if (event.button === 1) closeTab(tab.id)
              }}
              onContextMenu={(event) => {
                event.preventDefault()
                openContextMenu(event.clientX, event.clientY, [
                  { label: '关闭', shortcut: formatShortcut('⌘W'), action: () => closeTab(tab.id) },
                  { label: '关闭其他标签页', action: () => closeOtherTabs(tab.id) },
                  { label: '关闭全部', action: () => closeAllTabs() },
                  { separator: true },
                  { label: '固定标签页', disabled: tab.pinned, action: () => pinTab(tab.id) },
                  { label: '复制相对路径', action: () => void copyPath(tab.path) },
                  {
                    label: '复制绝对路径',
                    action: () => void copyPath(absoluteForClipboard(tab.path), '绝对路径已复制')
                  },
                  { label: revealLabel, action: () => void api.workspace.reveal(tab.path) },
                  ...(tab.revision
                    ? []
                    : [
                        { separator: true },
                        {
                          label: '文件历史',
                          action: () => {
                            void useGitStore.getState().peekHistory(tab.path)
                          }
                        }
                      ])
                ])
              }}
              title={tab.revision ? `${tab.path} @ ${tab.revision}` : tab.path}
            >
              <FileIcon name={tab.path} size={12.5} />
              <span className="tab-title">{basename(tab.path)}</span>
              {tab.revision ? <span className="tab-revision">@{tab.revision.slice(0, 7)}</span> : null}
              <button
                className="tab-close"
                onClick={(event) => {
                  event.stopPropagation()
                  closeTab(tab.id)
                }}
                aria-label={`关闭 ${basename(tab.path)}`}
              >
                <X size={11} />
              </button>
            </div>
          )
        })}
      </div>
    </div>
  )
}
