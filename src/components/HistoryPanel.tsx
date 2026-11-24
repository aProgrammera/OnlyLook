import { History, X } from 'lucide-react'
import { useUiStore } from '@/store/ui'
import { useEditorStore } from '@/store/editor'

export function HistoryPanel() {
  const history = useUiStore((state) => state.history)
  const close = useUiStore((state) => state.closeHistory)
  if (!history.open) return null
  return (
    <div className="references-panel history-panel">
      <div className="references-head">
        <div className="references-title">
          <History size={13} />
          <span>{history.title}</span>
          {history.loading ? null : <span className="references-count">{history.commits.length}</span>}
        </div>
        <button className="icon-button small" onClick={close} aria-label="关闭历史">
          <X size={13} />
        </button>
      </div>
      <div className="references-list">
        {history.loading ? <div className="references-empty">正在读取…</div> : null}
        {history.error ? <div className="references-empty">{history.error}</div> : null}
        {!history.loading && !history.error && !history.commits.length ? (
          <div className="references-empty">这段没有提交记录</div>
        ) : null}
        {history.commits.map((commit) => (
          <button
            key={commit.hash}
            className="references-row history-row"
            onClick={() =>
              useEditorStore.getState().openFile(history.path, {
                revision: commit.hash,
                preview: true,
                repoRoot: history.repoRoot,
                repoPath: history.repoPath
              })
            }
          >
            <span className="references-line">{commit.shortHash}</span>
            <span className="references-text">{commit.subject}</span>
            <span className="dim history-meta">
              {commit.author} · {commit.date.slice(0, 10)}
            </span>
          </button>
        ))}
      </div>
    </div>
  )
}
