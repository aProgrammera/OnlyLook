import { describe, expect, it } from 'vitest'
import { extractWord, receiverBefore, wordBounds } from './editorBridge'

describe('extractWord', () => {
  it('extracts the word under the cursor', () => {
    expect(extractWord('hello world', 1)).toBe('hello')
    expect(extractWord('hello world', 7)).toBe('world')
  })

  it('falls back to the word before trailing whitespace or punctuation', () => {
    expect(extractWord('hello world', 6)).toBe('hello')
    expect(extractWord('value.foo()', 6)).toBe('value')
    expect(extractWord('return value', 7)).toBe('return')
  })

  it('returns empty text when there is no word before the cursor', () => {
    expect(extractWord('  value', 1)).toBe('')
    expect(extractWord('', 1)).toBe('')
  })
})

describe('extractWord with non-ASCII identifiers', () => {
  it('keeps CJK letters together with ASCII ones', () => {
    expect(extractWord('变量a = 1', 1)).toBe('变量a')
    expect(extractWord('变量a = 1', 3)).toBe('变量a')
    expect(extractWord('let 用户名 = x', 6)).toBe('用户名')
  })

  it('takes the word before the cursor when it sits on punctuation', () => {
    const line = '用户.保存('
    expect(extractWord(line, 6)).toBe('保存')
    expect(extractWord(line, 3)).toBe('用户')
    expect(extractWord('foo变量 + 1', 6)).toBe('foo变量')
  })

  it('treats characters outside the BMP as part of the word', () => {
    expect(extractWord('a𠀀b c', 1)).toBe('a𠀀b')
    expect(extractWord('a𠀀b c', 5)).toBe('a𠀀b')
  })

  it('keeps $ and _ as identifier characters', () => {
    expect(extractWord('$scope_x.y', 3)).toBe('$scope_x')
  })
})

describe('receiverBefore', () => {
  it('finds the receiver of a member access, including CJK names', () => {
    expect(receiverBefore('service.save()', 9)).toBe('service')
    expect(receiverBefore('用户.保存()', 4)).toBe('用户')
    expect(receiverBefore('value . name', 9)).toBe('value')
  })

  it('looks from the start of the word, so a cursor in the middle keeps the receiver', () => {
    const line = 'service.save()'
    const { start } = wordBounds(line, 12)
    expect(line.slice(start, wordBounds(line, 12).end)).toBe('save')
    expect(receiverBefore(line, start + 1)).toBe('service')
  })

  it('returns undefined when there is no receiver', () => {
    expect(receiverBefore('save()', 3)).toBeUndefined()
    expect(receiverBefore('1.5', 3)).toBeUndefined()
  })
})
