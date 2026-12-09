import { describe, expect, it } from 'vitest'
import type { RepoInfo } from '@shared/types'
import {
  absoluteForClipboard,
  basename,
  dirname,
  repoFilePath,
  repoForFile,
  setWorkspaceRoot,
  toAbsolute,
  toRelative,
  workspacePathForRepoFile
} from './path'

function repo(root: string): RepoInfo {
  return {
    root,
    relPath: '',
    name: 'repo',
    branch: 'main',
    detached: false,
    head: 'abc',
    upstream: null,
    ahead: 0,
    behind: 0,
    changeCount: 0
  }
}

describe('path helpers', () => {
  it('converts between workspace-relative and absolute paths', () => {
    setWorkspaceRoot('/Users/me/project')
    expect(toAbsolute('src/main.ts')).toBe('/Users/me/project/src/main.ts')
    expect(toRelative('/Users/me/project/src/main.ts')).toBe('src/main.ts')
    expect(toRelative('/Users/me/other/src/main.ts')).toBeNull()
    expect(toRelative('/Users/me/project')).toBe('')
  })

  it('accepts the native separators and drive case Git and Monaco produce', () => {
    setWorkspaceRoot('C:\\Work\\Repo')
    expect(toAbsolute('src\\main.ts')).toBe('C:/Work/Repo/src/main.ts')
    expect(toRelative('c:\\Work\\Repo\\src\\main.ts')).toBe('src/main.ts')
    expect(basename('C:\\Work\\Repo\\src\\main.ts')).toBe('main.ts')
    expect(dirname('C:\\Work\\Repo\\src\\main.ts')).toBe('C:/Work/Repo/src')
  })

  it('keeps the filesystem root usable as a workspace', () => {
    setWorkspaceRoot('/')
    expect(toAbsolute('Users/me/file.ts')).toBe('/Users/me/file.ts')
    expect(toRelative('/Users/me/file.ts')).toBe('Users/me/file.ts')
  })

  it('matches the deepest repository that contains a file', () => {
    setWorkspaceRoot('/ws')
    const outer = repo('/ws')
    const inner = repo('/ws/packages/app')
    expect(repoForFile([outer, inner], 'packages/app/src/index.ts')?.root).toBe('/ws/packages/app')
    expect(repoForFile([outer, inner], 'README.md')?.root).toBe('/ws')
    expect(repoFilePath(inner, 'packages/app/src/index.ts')).toBe('src/index.ts')
    expect(workspacePathForRepoFile(inner, 'src/index.ts')).toBe('packages/app/src/index.ts')
  })

  it('copies absolute paths with the native separator on Windows only', () => {
    setWorkspaceRoot('C:\\Work\\Repo')
    expect(absoluteForClipboard('src/main.ts', true)).toBe('C:\\Work\\Repo\\src\\main.ts')
    expect(absoluteForClipboard('src/main.ts', false)).toBe('C:/Work/Repo/src/main.ts')
    setWorkspaceRoot('/Users/me/project')
    expect(absoluteForClipboard('src/main.ts', false)).toBe('/Users/me/project/src/main.ts')
  })
})
