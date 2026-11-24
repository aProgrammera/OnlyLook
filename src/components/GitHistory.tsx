import { useCallback, useEffect, useState } from 'react'
import { loadJson, saveJson } from '@/lib/persist'
import { useGitStore } from '@/store/git'
import { CommitDetail } from './CommitDetail'
import { CommitList } from './CommitList'
import { RefsPanel } from './RefsPanel'
import { Resizer } from './Resizer'

export function GitHistory() {
  const repoRoot = useGitStore((state) => state.repoRoot)
  const commits = useGitStore((state) => state.commits)
  const loading = useGitStore((state) => state.loading)
  const loadLog = useGitStore((state) => state.loadLog)
  const refsOpen = useGitStore((state) => state.refsOpen)
  const listOpen = useGitStore((state) => state.listOpen)
  const logRoot = useGitStore((state) => state.logRoot)
  const [refsWidth, setRefsWidth] = useState(() => loadJson('glance:gitRefsWidth', 226))
  const [listWidth, setListWidth] = useState(() => loadJson('glance:gitListWidth', 390))

  const resizeRefs = useCallback((delta: number) => {
    setRefsWidth((current) => {
      const next = Math.min(360, Math.max(180, current + delta))
      saveJson('glance:gitRefsWidth', next)
      return next
    })
  }, [])

  const resizeList = useCallback((delta: number) => {
    setListWidth((current) => {
      const next = Math.min(620, Math.max(300, current + delta))
      saveJson('glance:gitListWidth', next)
      return next
    })
  }, [])

  useEffect(() => {
    if (repoRoot && !commits.length && !loading && logRoot !== repoRoot) void loadLog(true)
  }, [repoRoot, commits.length, loading, logRoot])

  return (
    <div className="git-history">
      {refsOpen ? (
        <div className="git-refs-column" style={{ width: refsWidth }}>
          <RefsPanel />
          <Resizer
            orientation="vertical"
            onDrag={resizeRefs}
            onDoubleClick={() => {
              setRefsWidth(226)
              saveJson('glance:gitRefsWidth', 226)
            }}
          />
        </div>
      ) : null}
      {listOpen ? (
        <div className="git-list-column" style={{ width: listWidth }}>
          <CommitList />
          <Resizer
            orientation="vertical"
            onDrag={resizeList}
            onDoubleClick={() => {
              setListWidth(390)
              saveJson('glance:gitListWidth', 390)
            }}
          />
        </div>
      ) : null}
      <div className="git-detail-column">
        <CommitDetail />
      </div>
    </div>
  )
}