import { useEffect, useRef } from 'react'
import { useUiStore } from '@/store/ui'

export function ContextMenu() {
  const menu = useUiStore((state) => state.contextMenu)
  const close = useUiStore((state) => state.closeContextMenu)
  const ref = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (!menu) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') close()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [menu, close])

  if (!menu) return null
  const width = 220
  const height = Math.min(menu.items.length * 30 + 12, 360)
  const x = Math.max(8, Math.min(menu.x, window.innerWidth - width - 8))
  const y = Math.max(8, Math.min(menu.y, window.innerHeight - height - 8))

  return (
    <div className="context-layer" onMouseDown={close} onContextMenu={(event) => event.preventDefault()}>
      <div
        ref={ref}
        className="context-menu"
        style={{ left: x, top: y, width }}
        onMouseDown={(event) => event.stopPropagation()}
      >
        {menu.items.map((item, index) =>
          item.separator ? (
            <div key={`sep-${index}`} className="context-separator" />
          ) : (
            <button
              key={`${item.label}-${index}`}
              className={`context-item ${item.danger ? 'danger' : ''}`}
              disabled={item.disabled}
              onClick={() => {
                close()
                item.action?.()
              }}
            >
              <span>{item.label}</span>
              {item.shortcut ? <kbd>{item.shortcut}</kbd> : null}
            </button>
          )
        )}
      </div>
    </div>
  )
}
