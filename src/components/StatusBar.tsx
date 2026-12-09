import { AlertCircle, Check, GitBranch, Loader2, Lock, UserRound } from 'lucide-react'
import { useEditorStore } from '@/store/editor'
import { useUiStore } from '@/store/ui'
import { repoOf, useGitStore } from '@/store/git'
import { useWorkspaceStore } from '@/store/workspace'
import { repoForFile } from '@/lib/path'
import { languageForPath, languageName } from '@/lib/lang'
import { formatNumber } from '@/lib/format'
import { showGitView } from '@/lib/actions'

export function StatusBar() {
  const workspace = useWorkspaceStore((state) => state.workspace)
  const repos = useWorkspaceStore((state) => state.repos)
  const statuses = useWorkspaceStore((state) => state.statuses)
  const indexStatus = useWorkspaceStore((state) => state.indexStatus)
  const tabs = useEditorStore((state) => state.tabs)
  const activeTabId = useEditorStore((state) => state.activeTabId)
  const cursor = useEditorStore((state) => state.cursor)
  const encoding = useEditorStore((state) => state.encoding) ?? 'UTF-8'
  const blameEnabled = useEditorStore((state) => state.blameEnabled)
  const toggleBlame = useEditorStore((state) => state.toggleBlame)
  const setMode = useUiStore((state) => state.setMode)
  const selectedRepoRoot = useGitStore((state) => state.repoRoot)

  const tab = tabs.find((item) => item.id === activeTabId)
  const repo = tab
    ? repoForFile(repos, tab.path)
    : repoOf(selectedRepoRoot) ?? repos[0] ?? null
  const status = repo ? statuses[repo.root] : null
  const branch = status?.branch ?? repo?.branch ?? null
  const changeCount = status?.files.length ?? repo?.changeCount ?? 0
  const language = tab ? languageForPath(tab.path) : ''

  return (
    <footer className="statusbar">
      <div className="statusbar-left">
        {repo ? (
          <button
            className="status-item status-git"
            onClick={() => {
              setMode('git')
              showGitView('changes')
            }}
            title={`${repo.name} · ${branch ?? 'detached HEAD'}`}
          >
            <GitBranch size={11} />
            <span>{branch ?? 'detached'}</span>
            {changeCount ? <span className="status-badge">{changeCount}</span> : null}
          </button>
        ) : (
          <span className="status-item dim">未检测到 Git 仓库</span>
        )}
        {indexStatus.phase === 'indexing' || indexStatus.phase === 'scanning' ? (
          <span className="status-item" title="正在建立符号索引">
            <Loader2 size={11} className="spin" />
            <span>
              {indexStatus.phase === 'scanning'
                ? '扫描文件…'
                : `索引 ${formatNumber(indexStatus.filesDone)}/${formatNumber(indexStatus.filesTotal)}`}
            </span>
          </span>
        ) : indexStatus.phase === 'ready' ? (
          <span className="status-item dim" title="工作区符号索引">
            <Check size={11} />
            {formatNumber(indexStatus.symbols)} 个符号
          </span>
        ) : indexStatus.phase === 'error' ? (
          <span className="status-item status-error" title={indexStatus.error ?? '索引失败'}>
            <AlertCircle size={11} />
            索引失败
          </span>
        ) : null}
        {tab ? (
          <button
            className={`status-item status-blame ${blameEnabled ? 'on' : 'dim'}`}
            title={
              blameEnabled
                ? '行首显示作者与时间；单击标注查看该行历史（点击关闭）'
                : '点击在行首显示每行的作者与时间'
            }
            onClick={toggleBlame}
          >
            <UserRound size={11} />
            Blame
          </button>
        ) : null}
        {!workspace ? <span className="status-item dim">OnlyLook</span> : null}
      </div>

      <div className="statusbar-right">
        {tab ? (
          <>
            <span className="status-item dim">
              Ln {cursor.line}, Col {cursor.column}
            </span>
            <span className="status-item dim">{languageName(language)}</span>
            <span
              className="status-item dim"
              title={
                encoding === 'UTF-8'
                  ? undefined
                  : `按 ${encoding} 解码显示，只读，不会改写原文件`
              }
            >
              {encoding}
            </span>
            <span className="status-item dim">
              <Lock size={10} />
              只读
            </span>
          </>
        ) : (
          <span className="status-item dim">OnlyLook</span>
        )}
      </div>
    </footer>
  )
}
