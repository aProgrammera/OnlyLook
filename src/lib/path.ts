import type { RepoInfo } from '@shared/types'

let workspaceRoot = ''

export function setWorkspaceRoot(root: string): void {
  workspaceRoot = root.replace(/\/+$/, '')
}

export function toAbsolute(relPath: string): string {
  if (!workspaceRoot) return relPath
  return `${workspaceRoot}/${relPath.replace(/^\/+/, '')}`
}

export function toRelative(absPath: string): string | null {
  if (!workspaceRoot) return absPath
  const normalized = absPath.replace(/\/+$/, '')
  if (normalized === workspaceRoot) return ''
  if (normalized.startsWith(workspaceRoot + '/')) return normalized.slice(workspaceRoot.length + 1)
  return null
}

export function basename(path: string): string {
  const clean = path.replace(/\/+$/, '')
  const index = clean.lastIndexOf('/')
  return index === -1 ? clean : clean.slice(index + 1)
}

export function dirname(path: string): string {
  const index = path.lastIndexOf('/')
  if (index === -1) return ''
  return path.slice(0, index)
}

export function extname(path: string): string {
  const name = basename(path)
  const index = name.lastIndexOf('.')
  return index <= 0 ? '' : name.slice(index)
}

export function repoForFile(repos: RepoInfo[], relPath: string): RepoInfo | null {
  const abs = toAbsolute(relPath)
  let best: RepoInfo | null = null
  let bestLength = -1
  for (const repo of repos) {
    const root = repo.root.replace(/\/+$/, '')
    if (abs === root || abs.startsWith(root + '/')) {
      if (root.length > bestLength) {
        best = repo
        bestLength = root.length
      }
    }
  }
  return best
}

export function repoFilePath(repo: RepoInfo, workspaceRel: string): string | null {
  const abs = toAbsolute(workspaceRel)
  const root = repo.root.replace(/\/+$/, '')
  if (abs === root) return ''
  if (abs.startsWith(root + '/')) return abs.slice(root.length + 1)
  return null
}

export function workspacePathForRepoFile(repo: RepoInfo, repoRel: string): string | null {
  const abs = `${repo.root.replace(/\/+$/, '')}/${repoRel.replace(/^\/+/, '')}`
  return toRelative(abs)
}

