import { describe, expect, it } from 'vitest'
import { editorMenuItems } from './editorMenu'

describe('editorMenuItems', () => {
  it('uses the app menu instead of the editor defaults', () => {
    const labels = editorMenuItems('', 'src/A.java').map((item) => item.label)
    expect(labels).toContain('转到定义')
    expect(labels).toContain('查找引用')
    expect(labels).not.toContain('Go to Definition')
    expect(labels).not.toContain('Peek')
    expect(labels).not.toContain('F12')
  })

  it('offers copy only when text is selected', () => {
    expect(editorMenuItems('', 'src/A.java').some((item) => item.label === '复制')).toBe(false)
    expect(editorMenuItems('missing', 'src/A.java').some((item) => item.label === '复制')).toBe(true)
  })

  it('keeps a diff selection to copy', () => {
    const labels = editorMenuItems('row', null).map((item) => item.label)
    expect(labels).toEqual(['复制'])
  })
})