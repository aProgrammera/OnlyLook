import { useMemo, useState, type ReactNode } from 'react'
import {
  ChevronDown,
  ChevronRight,
  FileDiff,
  FileText,
  GitFork,
  Search,
  Tag,
  X
} from 'lucide-react'
import { useGitStore } from '@/store/git'
import { useWorkspaceStore } from '@/store/workspace'
import { basename } from '@/lib/path'

function Section({
  title,
  count,
  open,
  onToggle,
  children
}: {
  title: string
  count: number
  open: boolean
  onToggle: () => void
  children: ReactNode
}) {
  return (
    <div className="refs-section">
      <button className="refs-section-head" onClick={onToggle}>
        {open ? <ChevronDown size={11} /> : <ChevronRight size={11} />}
        <span>{title}</span>
        <span className="refs-section-count">{count}</span>
      </button>
      {open ? <div className="refs-section-body">{children}</div> : null}
    </div>
  )
}

export function RefsPanel() {
  const branches = useGitStore((state) => state.branches)
  const tags = useGitStore((state) => state.tags)
  const scope = useGitStore((state) => state.scope)
  const setScope = useGitStore((state) => state.setScope)
  const refsFilter = useGitStore((state) => state.refsFilter)
  const setRefsFilter = useGitStore((state) => state.setRefsFilter)
  const gitTab = useGitStore((state) => state.gitTab)
  const setGitTab = useGitStore((state) => state.setGitTab)
  const fileHistoryPath = useGitStore((state) => state.fileHistoryPath)
  const clearFileHistory = useGitStore((state) => state.clearFileHistory)
  const repoRoot = useGitStore((state) => state.repoRoot)
  const statuses = useWorkspaceStore((state) => state.statuses)
  const [localOpen, setLocalOpen] = useState(true)
  const [remoteOpen, setRemoteOpen] = useState(false)
  const [tagsOpen, setTagsOpen] = useState(true)

  const filter = refsFilter.trim().toLowerCase()
  const localBranches = useMemo(
    () =>
      branches.filter(
        (branch) =>
          !branch.remote && (!filter || branch.name.toLowerCase().includes(filter))
      ),
    [branches, filter]
  )
  const remoteBranches = useMemo(
    () =>
      branches.filter(
        (branch) =>
          branch.remote && (!filter || branch.name.toLowerCase().includes(filter))
      ),
    [branches, filter]
  )
  const filteredTags = useMemo(
    () => tags.filter((tag) => !filter || tag.name.toLowerCase().includes(filter)),
    [tags, filter]
  )
  const changeCount = repoRoot ? statuses[repoRoot]?.files.length ?? 0 : 0

  return (
    <div className="refs-panel">
      <div className="refs-filter">
        <Search size={12} />
        <input
          value={refsFilter}
          onChange={(event) => setRefsFilter(event.target.value)}
          placeholder="筛选分支与标签"
          spellCheck={false}
        />
        {refsFilter ? (
          <button className="refs-filter-clear" onClick={() => setRefsFilter('')} aria-label="清空筛选">
            <X size={11} />
          </button>
        ) : null}
      </div>

      <div className="refs-scroll">
        <button
          className={`refs-item ${gitTab === 'changes' ? 'active' : ''}`}
          onClick={() => setGitTab('changes')}
        >
          <FileDiff size={13} />
          <span className="refs-item-name">工作区变更</span>
          {changeCount ? <span className="refs-item-badge">{changeCount}</span> : null}
        </button>

        {fileHistoryPath && scope.kind === 'file' ? (
          <div className="refs-file-history">
            <FileText size={12} />
            <span className="truncate" title={fileHistoryPath}>
              {basename(fileHistoryPath)}
            </span>
            <button onClick={() => void clearFileHistory()} aria-label="退出文件历史">
              <X size={11} />
            </button>
          </div>
        ) : null}

        <button
          className={`refs-item ${scope.kind === 'all' && gitTab === 'history' ? 'active' : ''}`}
          onClick={() => {
            setGitTab('history')
            void setScope({ kind: 'all', value: null, label: '全部分支' })
          }}
        >
          <GitFork size={13} />
          <span className="refs-item-name">全部分支</span>
        </button>

        <Section
          title="本地分支"
          count={localBranches.length}
          open={localOpen}
          onToggle={() => setLocalOpen(!localOpen)}
        >
          {localBranches.map((branch) => (
            <button
              key={branch.fullName}
              className={`refs-branch ${scope.kind === 'branch' && scope.value === branch.name ? 'active' : ''}`}
              title={`${branch.name}\n${branch.subject}`}
              onClick={() => {
                setGitTab('history')
                void setScope({ kind: 'branch', value: branch.name, label: branch.name })
              }}
            >
              <span className={`refs-branch-dot ${branch.current ? 'current' : ''}`} />
              <span className="refs-branch-name">{branch.name}</span>
              {branch.current ? <span className="refs-branch-current">HEAD</span> : null}
            </button>
          ))}
          {!localBranches.length ? <div className="refs-empty">没有本地分支</div> : null}
        </Section>

        <Section
          title="远程分支"
          count={remoteBranches.length}
          open={remoteOpen}
          onToggle={() => setRemoteOpen(!remoteOpen)}
        >
          {remoteBranches.map((branch) => (
            <button
              key={branch.fullName}
              className={`refs-branch ${scope.kind === 'branch' && scope.value === branch.name ? 'active' : ''}`}
              title={`${branch.name}\n${branch.subject}`}
              onClick={() => {
                setGitTab('history')
                void setScope({ kind: 'branch', value: branch.name, label: branch.name })
              }}
            >
              <span className="refs-branch-dot remote" />
              <span className="refs-branch-name">{branch.name}</span>
            </button>
          ))}
          {!remoteBranches.length ? <div className="refs-empty">没有远程分支</div> : null}
        </Section>

        <Section
          title="标签"
          count={filteredTags.length}
          open={tagsOpen}
          onToggle={() => setTagsOpen(!tagsOpen)}
        >
          {filteredTags.map((tag) => (
            <button
              key={tag.name}
              className={`refs-branch ${scope.kind === 'tag' && scope.value === tag.name ? 'active' : ''}`}
              title={`${tag.name}\n${tag.subject}`}
              onClick={() => {
                setGitTab('history')
                void setScope({ kind: 'tag', value: tag.name, label: tag.name })
              }}
            >
              <Tag size={11} />
              <span className="refs-branch-name">{tag.name}</span>
            </button>
          ))}
          {!filteredTags.length ? <div className="refs-empty">没有标签</div> : null}
        </Section>
      </div>
    </div>
  )
}
