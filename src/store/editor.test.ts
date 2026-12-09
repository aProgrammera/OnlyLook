import { beforeEach, describe, expect, it } from 'vitest'
import { useEditorStore } from './editor'

const store = () => useEditorStore.getState()

function open(path: string, line?: number): void {
  store().openFile(path, { pin: true, line })
}

function moveCursor(line: number, column = 1): void {
  useEditorStore.setState({ cursor: { line, column }, cursorTabId: store().activeTabId })
}

describe('editor store 关闭其他标签页', () => {
  beforeEach(() => store().reset())

  it('固定过的标签也一并关闭，只留下目标', () => {
    open('a.ts')
    open('b.ts')
    open('c.ts')
    store().closeOtherTabs('b.ts')

    expect(store().tabs.map((tab) => tab.id)).toEqual(['b.ts'])
    expect(store().activeTabId).toBe('b.ts')
  })

  it('清理预览标签、定位请求，以及不属于保留标签的光标记录', () => {
    store().openFile('a.ts', { preview: true })
    open('b.ts')
    store().setReveal('a.ts', 3, 1)
    useEditorStore.setState({
      positions: { 'a.ts': { line: 3, column: 1 }, 'b.ts': { line: 9, column: 2 } }
    })
    store().closeOtherTabs('b.ts')

    expect(store().previewTabId).toBeNull()
    expect(store().reveal).toBeNull()
    expect(store().positions).toEqual({ 'b.ts': { line: 9, column: 2 } })
  })

  it('目标是预览标签时保持其预览状态，定位请求保留', () => {
    open('a.ts')
    store().openFile('b.ts', { preview: true, line: 5 })
    store().closeOtherTabs('b.ts')

    expect(store().previewTabId).toBe('b.ts')
    expect(store().reveal?.tabId).toBe('b.ts')
  })

  it('目标标签不存在时什么都不做', () => {
    open('a.ts')
    store().closeOtherTabs('missing.ts')
    expect(store().tabs.map((tab) => tab.id)).toEqual(['a.ts'])
  })
})

describe('editor store 后退前进回到离开时的位置', () => {
  beforeEach(() => store().reset())

  it('从 A 的第 100 行跳到 B 再后退，回到第 100 行而不是打开时的位置', () => {
    open('A.ts', 1)
    moveCursor(100, 7)
    open('B.ts')
    store().navigateBack()

    expect(store().activeTabId).toBe('A.ts')
    expect(store().reveal).toMatchObject({ tabId: 'A.ts', line: 100, column: 7 })
  })

  it('同一文件内跳转（例如转到定义）之前的位置也会被记住', () => {
    open('A.ts', 1)
    moveCursor(40, 3)
    open('A.ts', 200)
    store().navigateBack()

    expect(store().reveal).toMatchObject({ tabId: 'A.ts', line: 40, column: 3 })
  })

  it('后退再前进，B 也回到离开时的位置', () => {
    open('A.ts', 1)
    moveCursor(100)
    open('B.ts', 1)
    moveCursor(7, 3)
    store().navigateBack()
    expect(store().reveal).toMatchObject({ tabId: 'A.ts', line: 100 })

    moveCursor(100)
    store().navigateForward()
    expect(store().activeTabId).toBe('B.ts')
    expect(store().reveal).toMatchObject({ tabId: 'B.ts', line: 7, column: 3 })
  })

  it('光标属于别的标签时（新标签还没加载完），不会写进当前历史条目', () => {
    open('A.ts', 1)
    moveCursor(100)
    store().activateTab('A.ts')
    open('B.ts', 1)
    // B 尚未加载，store 里的光标仍是 A 的；此时又打开 C。
    open('C.ts', 1)
    const entryB = store().history.find((entry) => entry.tabId === 'B.ts')
    expect(entryB?.line).toBe(1)
  })

  it('从历史恢复打开文件时不改写历史', () => {
    open('A.ts', 1)
    open('B.ts', 1)
    const before = store().history.map((entry) => ({ ...entry }))
    moveCursor(55)
    store().navigateBack()
    expect(store().history[1].line).toBe(55)
    expect(store().history[0]).toEqual(before[0])
  })
})

describe('editor store reset', () => {
  it('清掉光标记录、编码和历史', () => {
    open('a.ts')
    useEditorStore.setState({ positions: { 'a.ts': { line: 3, column: 1 } } })
    store().setEncoding('GBK')
    store().reset()

    expect(store().positions).toEqual({})
    expect(store().encoding).toBeNull()
    expect(store().history).toEqual([])
  })
})
