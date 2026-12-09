import { useEffect, useState } from 'react'
import {
  ChevronDown,
  Code2,
  FileDiff,
  FolderGit2,
  GitBranch,
  History,
  List,
  PanelLeft,
  RefreshCw
} from 'lucide-react'
import { activeFile, chooseWorkspaceWithSync } from '@/lib/actions'
import { useGitStore } from '@/store/git'
import { useUiStore } from '@/store/ui'
import { useWorkspaceStore } from '@/store/workspace'
import { ChangesView } from './ChangesView'
import { GitHistory } from './GitHistory'

export function GitView() {
  const repos = useWorkspaceStore((state) => state.repos)
  const statuses = useWorkspaceStore((state) => state.statuses)
  const workspace = useWorkspaceStore((state) => state.workspace)
  const repoRoot = useGitStore((state) => state.repoRoot)
  const gitTab = useGitStore((state) => state.gitTab)
  const setGitTab = useGitStore((state) => state.setGitTab)
  const setRepo = useGitStore((state) => state.setRepo)
  const ensureRepo = useGitStore((state) => state.ensureRepo)
  const refresh = useGitStore((state) => state.refresh)
  const refsOpen = useGitStore((state) => state.refsOpen)
  const listOpen = useGitStore((state) => state.listOpen)
  const toggleRefs = useGitStore((state) => state.toggleRefs)
  const toggleList = useGitStore((state) => state.toggleList)
  const setMode = useUiStore((state) => state.setMode)
  const [repoMenuOpen, setRepoMenuOpen] = useState(false)

  const repo = repos.find((item) => item.root === repoRoot) ?? null
  const status = repo ? statuses[repo.root] : null
  const changes = status?.files.length ?? repo?.changeCount ?? 0

  useEffect(() => {
    if (repos.length) ensureRepo(activeFile()?.path ?? null)
  }, [repos, repoRoot])

  if (!workspace) return null

  if (!repos.length) {
    return (
      <section className="git-view">
        <div className="git-empty">
          <div className="git-empty-mark">
            <GitBranch size={30} strokeWidth={1.3} />
          </div>
          <h2>这个工作区没有 Git 仓库</h2>
          <p>会自动发现子目录里的仓库，也可以打开另一个文件夹。</p>
          <div className="git-empty-actions">
            <button
              className="secondary-button"
              onClick={() => void useWorkspaceStore.getState().refreshRepos()}
            >
              <RefreshCw size={13} />
              重新扫描
            </button>
            <button className="primary-button" onClick={() => void chooseWorkspaceWithSync()}>
              <FolderGit2 size={14} />
              打开文件夹
            </button>
          </div>
        </div>
      </section>
    )
  }

  return (
    <section className="git-view">
      <header className="git-header">
        <div className="git-repo-switcher-wrap">
          <button
            className={`git-repo-switcher ${repoMenuOpen ? 'open' : ''}`}
            onClick={() => setRepoMenuOpen(!repoMenuOpen)}
          >
            <FolderGit2 size={14} />
            <span className="git-repo-name">{repo?.name ?? '选择仓库'}</span>
            {repo ? <span className="git-repo-branch">{repo.branch ?? 'detached'}</span> : null}
            <ChevronDown size={12} />
          </button>
          {repoMenuOpen ? (
            <>
              <div className="click-catcher" onMouseDown={() => setRepoMenuOpen(false)} />
              <div className="repo-popover">
                <div className="repo-popover-head">仓库</div>
                {repos.map((item) => (
                  <button
                    key={item.root}
                    className={`repo-option ${item.root === repoRoot ? 'current' : ''}`}
                    onClick={() => {
                      setRepoMenuOpen(false)
                      void setRepo(item.root)
                    }}
                  >
                    <GitBranch size={13} />
                    <span className="repo-option-name">{item.name}</span>
                    <span className="repo-option-branch">{item.branch ?? 'detached'}</span>
                    {item.changeCount ? <span className="repo-option-count">{item.changeCount}</span> : null}
                  </button>
                ))}
                <div className="repo-popover-foot">{workspace.path}</div>
              </div>
            </>
          ) : null}
        </div>

        <div className="git-tabs">
          <button
            className={`git-tab ${gitTab === 'history' ? 'active' : ''}`}
            onClick={() => setGitTab('history')}
          >
            <History size={13} />
            历史
          </button>
          <button
            className={`git-tab ${gitTab === 'changes' ? 'active' : ''}`}
            onClick={() => setGitTab('changes')}
          >
            <FileDiff size={13} />
            变更
            {changes ? <span className="git-tab-badge">{changes}</span> : null}
          </button>
        </div>

        <div className="git-header-actions">
          <button
            className={`icon-button ${refsOpen ? '' : 'is-off'}`}
            title={refsOpen ? '收起分支与标签面板' : '展开分支与标签面板'}
            aria-label="切换分支与标签面板"
            aria-pressed={refsOpen}
            onClick={toggleRefs}
          >
            <PanelLeft size={14} />
          </button>
          <button
            className={`icon-button ${listOpen ? '' : 'is-off'}`}
            title={listOpen ? '收起提交列表面板' : '展开提交列表面板'}
            aria-label="切换提交列表面板"
            aria-pressed={listOpen}
            onClick={toggleList}
          >
            <List size={14} />
          </button>
          <button
            className="icon-button"
            title="刷新 Git"
            aria-label="刷新 Git"
            onClick={() => void refresh()}
          >
            <RefreshCw size={14} />
          </button>
          <button
            className="git-back-code"
            title="返回代码"
            onClick={() => setMode('code')}
          >
            <Code2 size={13} />
            代码
          </button>
        </div>
      </header>

      {gitTab === 'history' ? <GitHistory /> : <ChangesView />}
    </section>
  )
}
