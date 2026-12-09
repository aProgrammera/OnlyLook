import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { FileContent } from '@shared/types'
import { deferred } from '@/store/testing'
import {
  clearModels,
  getWorkspaceModel,
  invalidateModels,
  isModelLoadCanceled,
  pinModel,
  reloadModel,
  unpinModel
} from './models'
import { setWorkspaceRoot } from './path'

const { readFile, fileAtRev, createModel } = vi.hoisted(() => ({
  readFile: vi.fn(),
  fileAtRev: vi.fn(),
  createModel: vi.fn()
}))

vi.mock('@/lib/api', () => ({
  api: { workspace: { readFile }, git: { fileAtRev } },
  events: {}
}))

vi.mock('monaco-editor/editor/editor.api', () => ({
  Uri: {
    file: (path: string) => ({ path, with: (change: { query: string }) => ({ path, ...change }) })
  },
  editor: { createModel }
}))

interface FakeModel {
  value: string
  disposed: boolean
  getValue: () => string
  setValue: (value: string) => void
  updateOptions: () => void
  dispose: () => void
}

function file(path: string, content: string, extra: Partial<FileContent> = {}): FileContent {
  return {
    path,
    content,
    size: content.length,
    mtimeMs: 1,
    language: 'plaintext',
    isBinary: false,
    truncated: false,
    encoding: 'UTF-8',
    ...extra
  }
}

describe('models 缓存', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    setWorkspaceRoot('/ws')
    clearModels()
    createModel.mockImplementation((content: string): FakeModel => {
      const model: FakeModel = {
        value: content,
        disposed: false,
        getValue: () => model.value,
        setValue: (value) => {
          model.value = value
        },
        updateOptions: () => undefined,
        dispose: () => {
          model.disposed = true
        }
      }
      return model
    })
  })

  it('同一个文件并发加载只读一次、只建一个模型', async () => {
    const pending = deferred<FileContent>()
    readFile.mockReturnValueOnce(pending.promise)

    const first = getWorkspaceModel('a.ts')
    const second = getWorkspaceModel('a.ts')
    pending.resolve(file('a.ts', 'one'))
    const [a, b] = await Promise.all([first, second])

    expect(readFile).toHaveBeenCalledTimes(1)
    expect(createModel).toHaveBeenCalledTimes(1)
    expect(a.model).toBe(b.model)
    expect((await getWorkspaceModel('a.ts')).model).toBe(a.model)
    expect(readFile).toHaveBeenCalledTimes(1)
  })

  it('读取失败后不残留在途记录，可以重新加载', async () => {
    readFile.mockRejectedValueOnce(new Error('读取失败')).mockResolvedValueOnce(file('a.ts', 'ok'))
    await expect(getWorkspaceModel('a.ts')).rejects.toThrow('读取失败')
    const loaded = await getWorkspaceModel('a.ts')

    expect(loaded.file?.content).toBe('ok')
    expect(createModel).toHaveBeenCalledTimes(1)
  })

  it('加载期间工作区切换（clearModels），结果被丢弃：不建模型、不写缓存', async () => {
    const pending = deferred<FileContent>()
    readFile.mockReturnValueOnce(pending.promise)
    const loading = getWorkspaceModel('a.ts')
    const rejected = loading.then(
      () => null,
      (error) => error
    )

    clearModels()
    pending.resolve(file('a.ts', 'old'))

    expect(isModelLoadCanceled(await rejected)).toBe(true)
    expect(createModel).not.toHaveBeenCalled()

    readFile.mockResolvedValueOnce(file('a.ts', 'new'))
    const next = await getWorkspaceModel('a.ts')
    expect(next.file?.content).toBe('new')
    expect(createModel).toHaveBeenCalledTimes(1)
  })

  it('取消之后又发起的同 key 加载不受旧请求影响', async () => {
    const stale = deferred<FileContent>()
    const fresh = deferred<FileContent>()
    readFile.mockReturnValueOnce(stale.promise).mockReturnValueOnce(fresh.promise)

    const oldLoad = getWorkspaceModel('a.ts').catch((error) => error)
    clearModels()
    const newLoad = getWorkspaceModel('a.ts')
    fresh.resolve(file('a.ts', 'fresh'))
    const loaded = await newLoad
    stale.resolve(file('a.ts', 'stale'))
    expect(isModelLoadCanceled(await oldLoad)).toBe(true)

    expect(createModel).toHaveBeenCalledTimes(1)
    expect((loaded.model as unknown as FakeModel).value).toBe('fresh')
    expect((await getWorkspaceModel('a.ts')).model).toBe(loaded.model)
  })

  it('历史版本同样合并并发请求，并带上编码', async () => {
    const pending = deferred<FileContent>()
    fileAtRev.mockReturnValueOnce(pending.promise)
    const options = { revision: 'abc1234', repoRoot: '/ws', repoPath: 'a.ts' }
    const first = getWorkspaceModel('a.ts', options)
    const second = getWorkspaceModel('a.ts', options)
    pending.resolve(file('a.ts', 'old', { encoding: 'GBK' }))
    const [a, b] = await Promise.all([first, second])

    expect(fileAtRev).toHaveBeenCalledTimes(1)
    expect(a.model).toBe(b.model)
    expect(a.file?.encoding).toBe('GBK')
    expect(a.file?.revisionLabel).toBe('abc1234')
  })

  it('读盘期间文件又被改写，在途加载重读一次拿到最新内容', async () => {
    const stale = deferred<FileContent>()
    readFile.mockReturnValueOnce(stale.promise).mockResolvedValueOnce(file('a.ts', 'v2'))
    const loading = getWorkspaceModel('a.ts')

    invalidateModels(['a.ts'])
    stale.resolve(file('a.ts', 'v1'))
    const loaded = await loading

    expect(readFile).toHaveBeenCalledTimes(2)
    expect((loaded.model as unknown as FakeModel).value).toBe('v2')
  })

  it('reloadModel：内容没变返回 changed=false，不动模型', async () => {
    readFile.mockResolvedValueOnce(file('a.ts', 'same'))
    const { model } = await getWorkspaceModel('a.ts')
    const setValue = vi.spyOn(model, 'setValue')

    readFile.mockResolvedValueOnce(file('a.ts', 'same', { mtimeMs: 99 }))
    const result = await reloadModel('a.ts')

    expect(result.changed).toBe(false)
    expect(setValue).not.toHaveBeenCalled()
  })

  it('reloadModel：内容或展示相关元数据变化返回 changed=true 并原地更新', async () => {
    readFile.mockResolvedValueOnce(file('a.ts', 'v1'))
    const { model } = await getWorkspaceModel('a.ts')

    readFile.mockResolvedValueOnce(file('a.ts', 'v2'))
    expect((await reloadModel('a.ts')).changed).toBe(true)
    expect((model as unknown as FakeModel).value).toBe('v2')

    readFile.mockResolvedValueOnce(file('a.ts', 'v2', { encoding: 'GBK' }))
    expect((await reloadModel('a.ts')).changed).toBe(true)

    readFile.mockResolvedValueOnce(file('a.ts', 'v2', { encoding: 'GBK', truncated: true }))
    expect((await reloadModel('a.ts')).changed).toBe(true)
  })

  it('reloadModel：同一路径两次重载乱序返回，只应用后发的一次', async () => {
    readFile.mockResolvedValueOnce(file('a.ts', 'v0'))
    const { model } = await getWorkspaceModel('a.ts')
    const first = deferred<FileContent>()
    const second = deferred<FileContent>()
    readFile.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise)

    const older = reloadModel('a.ts')
    const newer = reloadModel('a.ts')
    second.resolve(file('a.ts', 'newer'))
    expect((await newer).changed).toBe(true)
    first.resolve(file('a.ts', 'older'))
    expect((await older).changed).toBe(false)

    expect((model as unknown as FakeModel).value).toBe('newer')
  })

  it('reloadModel：读盘期间工作区切换，不会改动新工作区里的同名文件', async () => {
    readFile.mockResolvedValueOnce(file('a.ts', 'old-ws'))
    await getWorkspaceModel('a.ts')
    const pending = deferred<FileContent>()
    readFile.mockReturnValueOnce(pending.promise)

    const reloading = reloadModel('a.ts')
    setWorkspaceRoot('/other')
    clearModels()
    readFile.mockResolvedValueOnce(file('a.ts', 'new-ws'))
    const { model } = await getWorkspaceModel('a.ts')
    pending.resolve(file('a.ts', 'stale'))

    expect((await reloading).changed).toBe(false)
    expect((model as unknown as FakeModel).value).toBe('new-ws')
  })

  it('invalidateModels 丢弃未固定的缓存，固定中的（正在显示）保留', async () => {
    readFile.mockResolvedValueOnce(file('a.ts', 'a')).mockResolvedValueOnce(file('b.ts', 'b'))
    const a = await getWorkspaceModel('a.ts')
    const b = await getWorkspaceModel('b.ts')
    pinModel('a.ts')

    invalidateModels(['a.ts', 'b.ts'])
    expect((a.model as unknown as FakeModel).disposed).toBe(false)
    expect((b.model as unknown as FakeModel).disposed).toBe(true)

    readFile.mockResolvedValueOnce(file('b.ts', 'b2'))
    const reopened = await getWorkspaceModel('b.ts')
    expect(reopened.model).not.toBe(b.model)

    unpinModel('a.ts')
    invalidateModels(['a.ts'])
    expect((a.model as unknown as FakeModel).disposed).toBe(true)
  })

  it('clearModels 销毁全部模型并清空固定状态', async () => {
    readFile.mockResolvedValueOnce(file('a.ts', 'a'))
    const a = await getWorkspaceModel('a.ts')
    pinModel('a.ts')
    clearModels()

    expect((a.model as unknown as FakeModel).disposed).toBe(true)
    readFile.mockResolvedValueOnce(file('a.ts', 'again'))
    const again = await getWorkspaceModel('a.ts')
    invalidateModels(['a.ts'])
    expect((again.model as unknown as FakeModel).disposed).toBe(true)
  })
})
