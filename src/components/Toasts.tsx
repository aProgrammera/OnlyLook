import { AlertCircle, Check, Info, X } from 'lucide-react'
import { useUiStore } from '@/store/ui'

export function Toasts() {
  const toasts = useUiStore((state) => state.toasts)
  const dismiss = useUiStore((state) => state.dismissToast)
  if (!toasts.length) return null
  return (
    <div className="toasts" role="status" aria-live="polite">
      {toasts.map((toast) => (
        <div key={toast.id} className={`toast toast-${toast.kind}`}>
          {toast.kind === 'success' ? (
            <Check size={13} />
          ) : toast.kind === 'error' ? (
            <AlertCircle size={13} />
          ) : (
            <Info size={13} />
          )}
          <span>{toast.message}</span>
          <button className="toast-close" onClick={() => dismiss(toast.id)} aria-label="关闭提示">
            <X size={11} />
          </button>
        </div>
      ))}
    </div>
  )
}
