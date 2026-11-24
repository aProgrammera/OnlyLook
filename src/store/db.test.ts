import { describe, expect, it } from 'vitest'
import { statementToRun } from './db'
import { PageBook } from './dbPages'

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => {
    resolve = done
  })
  return { promise, resolve }
}

describe('statementToRun', () => {
  it('runs the selection and keeps the editor text', () => {
    const text = statementToRun('select 1;\nselect 2 from t', 'select 2 from t')
    expect(text.execute).toBe('select 2 from t')
    expect(text.persist).toBe('select 1;\nselect 2 from t')
  })

  it('runs the whole editor when nothing is selected', () => {
    const text = statementToRun('  select 1  ')
    expect(text.execute).toBe('select 1')
    expect(text.persist).toBe('  select 1  ')
  })
})

describe('PageBook', () => {
  it('keeps the newer result when the same page is run again', async () => {
    const book = new PageBook<string>(6)
    const first = deferred<string>()
    const started = book.share('k', () => first.promise)
    const second = deferred<string>()
    const rerun = book.share('k', () => second.promise, true)
    second.resolve('new')
    await expect(rerun).resolves.toBe('new')
    first.resolve('old')
    await started
    let calls = 0
    await expect(
      book.share('k', () => {
        calls += 1
        return Promise.resolve('again')
      })
    ).resolves.toBe('new')
    expect(calls).toBe(0)
  })

  it('drops later pages when the statement is run again', async () => {
    const book = new PageBook<string>(6)
    await book.share('sql\0' + '0', () => Promise.resolve('p0'))
    await book.share('sql\0' + '1', () => Promise.resolve('p1'))
    book.invalidate('sql\0')
    let calls = 0
    const pending = book.share('sql\0' + '1', () => {
      calls += 1
      return Promise.resolve('next')
    })
    await expect(pending).resolves.toBe('next')
    expect(calls).toBe(1)
  })

  it('waits for the page already being fetched and cancels a different one', async () => {
    const book = new PageBook<string>(6)
    const background = deferred<string>()
    book.prefetch('page-1', () => background.promise)
    expect(book.preemptUnless('page-1')).toBe(false)
    const joined = book.share('page-1', () => Promise.resolve('other'))
    background.resolve('ready')
    await expect(joined).resolves.toBe('ready')

    const other = deferred<string>()
    book.prefetch('page-2', () => other.promise)
    expect(book.preemptUnless('page-9')).toBe(true)
    other.resolve('stale')
    await other.promise
    let calls = 0
    await expect(
      book.share('page-2', () => {
        calls += 1
        return Promise.resolve('fresh')
      })
    ).resolves.toBe('fresh')
    expect(calls).toBe(1)
  })

  it('forgets the oldest page and keeps the one just read', async () => {
    const book = new PageBook<number>(2)
    await book.share('a', () => Promise.resolve(1))
    await book.share('b', () => Promise.resolve(2))
    await book.share('c', () => Promise.resolve(3))
    let calls = 0
    await book.share('c', () => {
      calls += 1
      return Promise.resolve(9)
    })
    expect(calls).toBe(0)
    await book.share('a', () => {
      calls += 1
      return Promise.resolve(8)
    })
    expect(calls).toBe(1)
  })
})
