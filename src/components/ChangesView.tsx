import { useEffect, useMemo, useState } from 'react'
import { Check, FileDiff, RefreshCw } from 'lucide-react'
import type { GitStatusFile } from '@shared/types'
import { DiffView } from './DiffView'
import { FileIcon } from './FileIcon'
import { Resizer } from './Resizer'
import { Spinner } from './Spinner'
import { useGitStore, openWorkingFile, repoOf } from '@/store/git'
import { useWorkspaceStore } from '@/store/workspace'
import { basename, dirname } from '@/lib/path'
import { loadJson, saveJson } from '@/lib/persist'

const STATUS_COLORS: Record<string, string> = {
  A: 'var(--green)',
  M: 'var(--yellow)',
  D: 'var(--red)',
  R: 'var(--blue-strong)',
  C: 'var(--blue-strong)',
  U: 'var(--teal)',
  '!': 'var(--red-strong)',
  T: 'var(--purple)'
}

function ChangeGroup({
  title,
  files,
  selected,
  onSelect
}: {
  title: string
  files: GitStatusFile[]
  selected: GitStatusFile | null
  onSelect: (file: GitStatusFile) => void
}) {
  if (!files.length) return null
  return (
    <div className="change-group">
      <div className="change-group-head">
        <span>{title}</span>
        <span>{files.length}</span>
      </div>
      {files.map((file) => (
        <button
          key={`${file.kind}-${file.path}-${file.origPath ?? ''}`}
          className={`change-file ${selected?.path === file.path && selected?.kind === file.kind ? 'selected' : ''}`}
          onClick={() => onSelect(file)}
          title={file.origPath ? `${file.origPath} → ${file.path}` : file.path}
        >
          <FileIcon name={file.path} size={12} />
          <span className="change-file-name">{basename(file.path)}</span>
          <span className="change-file-dir">{dirname(file.path)}</span>
          <span className="change-file-status" style={{ color: STATUS_COLORS[file.status] ?? 'var(--text-2)' }}>
            {file.status}
          </span>
        </button>
      ))}
    </div>
  )
}

export function ChangesView() {
  const repoRoot = useGitStore((state) => state.repoRoot)
  const selectedFile = useGitStore((state) => state.selectedWorkingFile)
  const selectFile = useGitStore((state) => state.selectWorkingFile)
  const diff = useGitStore((state) => state.diff)
  const diffLoading = useGitStore((state) => state.diffLoading)
  const refresh = useGitStore((state) => state.refresh)
  const statuses = useWorkspaceStore((state) => state.statuses)
  const [listWidth, setListWidth] = useState(() => loadJson('glance:changesWidth', 320))
  const repo = repoOf(repoRoot)
  const status = repoRoot ? statuses[repoRoot] : null

  const total = useMemo(
    () =>
      status
        ? status.staged.length +
          status.unstaged.length +
          status.untracked.length +
          status.conflicted.length
        : 0,
    [status]
  )

  useEffect(() => {
    if (!status) return
    const all = [...status.staged, ...status.unstaged, ...status.untracked, ...status.conflicted]
    const current = useGitStore.getState().selectedWorkingFile
    if (current) {
      const fresh = all.find((file) => file.path === current.path && file.kind === current.kind)
      if (fresh) {
        // 状态刷新往往意味着内容被外部改动，diff 也要跟着重拉，避免停留在旧内容。
        void selectFile(fresh)
        return
      }
    }
    const first = all[0]
    if (first) void selectFile(first)
    else useGitStore.getState().clearWorkingSelection()
  }, [status, repoRoot])

  return (
    <div className="changes-view">
      <div className="changes-list" style={{ width: listWidth }}>
        <div className="changes-head">
          <div className="changes-title">
            <FileDiff size={13} />
            <span>工作区</span>
            {repo ? <span className="changes-branch">{repo.branch ?? 'detached'}</span> : null}
          </div>
          <button
            className="icon-button small"
            title="刷新工作区"
            aria-label="刷新工作区"
            onClick={() => void refresh()}
          >
            <RefreshCw size={12} />
          </button>
        </div>
        {!status ? (
          <div className="changes-loading">
            <Spinner size={14} />
            正在读取状态…
          </div>
        ) : total === 0 ? (
          <div className="changes-clean">
            <Check size={24} />
            <h3>工作树干净</h3>
            <p>没有未提交的改动。</p>
          </div>
        ) : (
          <div className="changes-scroll">
            <ChangeGroup
              title="已暂存"
              files={status.staged}
              selected={selectedFile}
              onSelect={(file) => void selectFile(file)}
            />
            <ChangeGroup
              title="未暂存"
              files={status.unstaged}
              selected={selectedFile}
              onSelect={(file) => void selectFile(file)}
            />
            <ChangeGroup
              title="未跟踪"
              files={status.untracked}
              selected={selectedFile}
              onSelect={(file) => void selectFile(file)}
            />
            <ChangeGroup
              title="冲突"
              files={status.conflicted}
              selected={selectedFile}
              onSelect={(file) => void selectFile(file)}
            />
          </div>
        )}
        <Resizer
          orientation="vertical"
          onDrag={(delta) => {
            const next = Math.min(520, Math.max(240, listWidth + delta))
            setListWidth(next)
            saveJson('glance:changesWidth', next)
          }}
          onDoubleClick={() => {
            setListWidth(320)
            saveJson('glance:changesWidth', 320)
          }}
        />
      </div>
      <div className="changes-diff">
        <DiffView
          diff={diff}
          loading={diffLoading}
          onOpen={
            selectedFile && repo && selectedFile.status !== 'D'
              ? () => openWorkingFile(repo, selectedFile.path)
              : undefined
          }
          openLabel="打开文件"
        />
      </div>
    </div>
  )
}
