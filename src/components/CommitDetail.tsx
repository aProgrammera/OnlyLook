import { useState } from 'react'
import {
  ChevronDown,
  ChevronRight,
  Copy,
  GitCommitHorizontal,
  GitMerge,
  UserRound
} from 'lucide-react'
import { DiffView } from './DiffView'
import { FileIcon } from './FileIcon'
import { useGitStore, openFileAtRevision, repoOf } from '@/store/git'
import { useUiStore } from '@/store/ui'
import { formatDate, timeAgo } from '@/lib/format'
import { loadJson, saveJson } from '@/lib/persist'
import { basename, dirname } from '@/lib/path'

const STATUS_COLORS: Record<string, string> = {
  A: 'var(--green)',
  M: 'var(--yellow)',
  D: 'var(--red)',
  R: 'var(--blue-strong)',
  C: 'var(--blue-strong)',
  T: 'var(--purple)'
}

export function CommitDetail() {
  const detail = useGitStore((state) => state.detail)
  const detailLoading = useGitStore((state) => state.detailLoading)
  const selectedFile = useGitStore((state) => state.selectedCommitFile)
  const selectFile = useGitStore((state) => state.selectCommitFile)
  const diff = useGitStore((state) => state.diff)
  const diffLoading = useGitStore((state) => state.diffLoading)
  const repoRoot = useGitStore((state) => state.repoRoot)
  const setMode = useUiStore((state) => state.setMode)
  const showToast = useUiStore((state) => state.showToast)
  const repo = repoOf(repoRoot)
  const [collapsed, setCollapsed] = useState(() =>
    loadJson('glance:gitDetailCollapsed', false)
  )

  const toggleCollapsed = () => {
    setCollapsed((value) => {
      saveJson('glance:gitDetailCollapsed', !value)
      return !value
    })
  }

  if (detailLoading) {
    return (
      <div className="commit-detail">
        <div className="detail-skeleton">
          <div className="skeleton-line wide" />
          <div className="skeleton-line" />
          <div className="skeleton-line short" />
          <div className="skeleton-files">
            <div className="skeleton-line" />
            <div className="skeleton-line" />
            <div className="skeleton-line" />
          </div>
        </div>
      </div>
    )
  }

  if (!detail) {
    return (
      <div className="commit-detail">
        <div className="detail-empty">
          <GitCommitHorizontal size={30} strokeWidth={1.3} />
          <h3>选择一个提交</h3>
          <p>左侧是提交图，选择任意提交查看改动与文件差异。</p>
        </div>
      </div>
    )
  }

  const copyHash = async () => {
    try {
      await navigator.clipboard.writeText(detail.hash)
      showToast('提交哈希已复制', 'success')
    } catch {
      showToast('复制失败', 'error')
    }
  }

  return (
    <div className="commit-detail">
      <div className="detail-header">
        <div className="detail-title-row">
          <h2>{detail.subject || '（无提交信息）'}</h2>
          <div className="detail-badges">
            {detail.isMerge ? (
              <span className="detail-badge merge">
                <GitMerge size={11} />
                merge
              </span>
            ) : null}
            {detail.isRoot ? <span className="detail-badge">root</span> : null}
          </div>
          <button
            className="detail-collapse"
            title={collapsed ? '展开提交信息与文件列表' : '收起提交信息与文件列表'}
            aria-label={collapsed ? '展开提交信息与文件列表' : '收起提交信息与文件列表'}
            aria-expanded={!collapsed}
            onClick={toggleCollapsed}
          >
            {collapsed ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
          </button>
        </div>
        {!collapsed && detail.body ? <pre className="detail-body">{detail.body}</pre> : null}
        <div className="detail-meta">
          <span className="detail-meta-item">
            <UserRound size={12} />
            {detail.author}
          </span>
          <span className="detail-meta-item" title={formatDate(detail.date)}>
            {timeAgo(detail.date)}
          </span>
          <button className="detail-meta-item detail-hash" onClick={() => void copyHash()}>
            <GitCommitHorizontal size={12} />
            <span className="mono">{detail.shortHash}</span>
            <Copy size={11} />
          </button>
          <span className="detail-meta-item dim">{formatDate(detail.date)}</span>
        </div>
        <div className="detail-stats">
          <span>{detail.files.length} 个文件</span>
          <span className="diff-add">+{detail.insertions}</span>
          <span className="diff-del">−{detail.deletions}</span>
          {detail.parents.length ? (
            <span className="dim">
              父提交 {detail.parents.map((parent) => parent.slice(0, 7)).join(' · ')}
            </span>
          ) : null}
        </div>
      </div>

      {collapsed ? null : (
        <div className="detail-files">
          {detail.files.length ? (
            detail.files.map((file) => (
              <button
                key={`${file.path}-${file.origPath ?? ''}`}
                className={`detail-file ${selectedFile?.path === file.path && selectedFile?.origPath === file.origPath ? 'selected' : ''}`}
                onClick={() => void selectFile(file)}
                title={file.origPath ? `${file.origPath} → ${file.path}` : file.path}
              >
                <FileIcon name={file.path} size={12} />
                <span className="detail-file-name">{basename(file.path)}</span>
                <span className="detail-file-dir">{dirname(file.path)}</span>
                {file.origPath ? (
                  <span className="detail-file-orig">← {basename(file.origPath)}</span>
                ) : null}
                <span
                  className="detail-file-status"
                  style={{ color: STATUS_COLORS[file.status] ?? 'var(--text-2)' }}
                >
                  {file.status}
                </span>
                {!file.binary ? (
                  <span className="detail-file-stats">
                    <span className="diff-add">+{file.additions}</span>
                    <span className="diff-del">−{file.deletions}</span>
                  </span>
                ) : (
                  <span className="detail-file-stats dim">bin</span>
                )}
              </button>
            ))
          ) : (
            <div className="detail-no-files">此提交没有文件变更</div>
          )}
        </div>
      )}

      <div className="detail-diff">
        <DiffView
          diff={diff}
          loading={diffLoading}
          onOpen={
            selectedFile && selectedFile.status !== 'D' && repo
              ? () => {
                  setMode('code')
                  openFileAtRevision(repo, detail.hash, selectedFile.path, 1)
                }
              : undefined
          }
          openLabel="在代码中打开"
        />
      </div>
    </div>
  )
}
