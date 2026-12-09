import type { RepoInfo } from '@shared/types'

const WINDOWS =
  typeof navigator !== 'undefined' && /Win/i.test(`${navigator.platform ?? ''} ${navigator.userAgent ?? ''}`)

let workspaceRoot = ''
let workspaceRootKey = ''

/** 统一分隔符并去掉末尾斜杠；Windows 的路径可能来自 Git、对话框或 Monaco，格式并不一致。 */
function normalizePath(path: string): string {
  const slashed = path.replace(/\\/g, '/')
  const trimmed = slashed.replace(/\/+$/, '')
  // 文件系统根目录本身就是斜杠，不能被当成“末尾斜杠”抹掉。
  if (trimmed === '' && slashed.startsWith('/')) return '/'
  if (/^[a-zA-Z]:$/.test(trimmed)) return `${trimmed}/`
  return trimmed
}

function pathKey(path: string): string {
  const normalized = normalizePath(path).replace(/^([a-zA-Z]):/, (_, drive: string) =>
    `${drive.toUpperCase()}:`
  )
  return WINDOWS ? normalized.toLowerCase() : normalized
}

function joinPath(root: string, rel: string): string {
  if (!rel) return root
  return root.endsWith('/') ? `${root}${rel}` : `${root}/${rel}`
}

/** `root` 是 `path` 的父路径时返回相对部分；大小写和分隔符差异按平台规则处理。 */
function relativeUnder(path: string, root: string): string | null {
  const normalized = normalizePath(path)
  const normalizedRoot = normalizePath(root)
  const key = pathKey(normalized)
  const rootKey = pathKey(normalizedRoot)
  if (key === rootKey) return ''
  const prefix = rootKey.endsWith('/') ? rootKey : `${rootKey}/`
  if (!key.startsWith(prefix)) return null
  // 大小写转换不改变长度，按原始路径切片可以保留原来的大小写。
  return normalized.slice(prefix.length)
}

export function setWorkspaceRoot(root: string): void {
  workspaceRoot = normalizePath(root)
  workspaceRootKey = pathKey(workspaceRoot)
}

export function toAbsolute(relPath: string): string {
  if (!workspaceRoot) return relPath
  const rel = relPath.replace(/\\/g, '/').replace(/^\/+/, '')
  return joinPath(workspaceRoot, rel)
}

/** 复制给用户的绝对路径：内部统一用 / ，Windows 上粘贴到资源管理器和命令行时用反斜杠。 */
export function absoluteForClipboard(relPath: string, windows = WINDOWS): string {
  const abs = toAbsolute(relPath)
  return windows ? abs.replace(/\//g, '\\') : abs
}

export function toRelative(absPath: string): string | null {
  if (!workspaceRoot) return normalizePath(absPath)
  return relativeUnder(absPath, workspaceRootKey ? workspaceRoot : '')
}

export function basename(path: string): string {
  const clean = normalizePath(path)
  const index = clean.lastIndexOf('/')
  return index === -1 ? clean : clean.slice(index + 1)
}

export function dirname(path: string): string {
  const clean = normalizePath(path)
  const index = clean.lastIndexOf('/')
  if (index === -1) return ''
  return clean.slice(0, index)
}

export function extname(path: string): string {
  const name = basename(path)
  const index = name.lastIndexOf('.')
  return index <= 0 ? '' : name.slice(index)
}

export function repoForFile(repos: RepoInfo[], relPath: string): RepoInfo | null {
  const abs = pathKey(toAbsolute(relPath))
  let best: RepoInfo | null = null
  let bestLength = -1
  for (const repo of repos) {
    const root = pathKey(repo.root)
    const prefix = root.endsWith('/') ? root : `${root}/`
    if (abs === root || abs.startsWith(prefix)) {
      if (root.length > bestLength) {
        best = repo
        bestLength = root.length
      }
    }
  }
  return best
}

export function repoFilePath(repo: RepoInfo, workspaceRel: string): string | null {
  return relativeUnder(toAbsolute(workspaceRel), repo.root)
}

export function workspacePathForRepoFile(repo: RepoInfo, repoRel: string): string | null {
  const rel = repoRel.replace(/\\/g, '/').replace(/^\/+/, '')
  return toRelative(joinPath(normalizePath(repo.root), rel))
}
