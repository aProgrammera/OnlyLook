import { useEffect } from 'react'
import { X } from 'lucide-react'
import { COMMANDS } from '@/lib/commands'
import { formatShortcut } from '@/lib/platform'
import { useUiStore } from '@/store/ui'

export function ShortcutsOverlay() {
  const open = useUiStore((state) => state.shortcutsOpen)
  const setOpen = useUiStore((state) => state.setShortcutsOpen)
  useEffect(() => {
    if (!open) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, setOpen])

  if (!open) return null

  const categories: string[] = []
  for (const command of COMMANDS) {
    if (command.shortcut && !categories.includes(command.category)) categories.push(command.category)
  }

  return (
    <div className="overlay-backdrop" onMouseDown={() => setOpen(false)}>
      <div className="shortcuts-panel" onMouseDown={(event) => event.stopPropagation()}>
        <div className="shortcuts-head">
          <div>
            <div className="eyebrow">Keyboard</div>
            <h2>键盘快捷键</h2>
          </div>
          <button className="icon-button" onClick={() => setOpen(false)} aria-label="关闭">
            <X size={15} />
          </button>
        </div>
        <div className="shortcuts-grid">
          {categories.map((category) => (
            <section key={category} className="shortcut-group">
              <h3>{category}</h3>
              {COMMANDS.filter(
                (command): command is typeof command & { shortcut: string } => Boolean(command.shortcut)
              )
                .filter((command) => command.category === category)
                .map((command) => (
                  <div key={command.id} className="shortcut-row">
                    <span>{command.title}</span>
                    <span className="shortcut-keys">
                      <kbd>{formatShortcut(command.shortcut)}</kbd>
                    </span>
                  </div>
                ))}
            </section>
          ))}
        </div>
      </div>
    </div>
  )
}
