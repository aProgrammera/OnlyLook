import { useRef } from 'react'

export function Resizer({
  orientation = 'vertical',
  onDrag,
  onDoubleClick
}: {
  orientation?: 'vertical' | 'horizontal'
  onDrag: (delta: number) => void
  onDoubleClick?: () => void
}) {
  const dragging = useRef(false)
  const last = useRef(0)

  return (
    <div
      className={`resizer resizer-${orientation}`}
      role="separator"
      aria-orientation={orientation}
      onPointerDown={(event) => {
        dragging.current = true
        last.current = orientation === 'vertical' ? event.clientX : event.clientY
        event.currentTarget.setPointerCapture(event.pointerId)
        document.body.classList.add(orientation === 'vertical' ? 'resizing-col' : 'resizing-row')
      }}
      onPointerMove={(event) => {
        if (!dragging.current) return
        const current = orientation === 'vertical' ? event.clientX : event.clientY
        const delta = current - last.current
        last.current = current
        if (delta) onDrag(delta)
      }}
      onPointerUp={(event) => {
        dragging.current = false
        event.currentTarget.releasePointerCapture(event.pointerId)
        document.body.classList.remove('resizing-col', 'resizing-row')
      }}
      onDoubleClick={onDoubleClick}
    />
  )
}
