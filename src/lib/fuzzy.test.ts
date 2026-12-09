import { describe, expect, it } from 'vitest'
import { fuzzyPath, fuzzyScore, rankFuzzy, rankPaths } from '@shared/fuzzy'

describe('fuzzyScore', () => {
  it('matches subsequences and reports positions', () => {
    const result = fuzzyScore('cst', 'src/main/java/cost/CostService.java')
    expect(result).not.toBeNull()
    expect(result!.positions.length).toBe(3)
  })

  it('prefers compact boundary matches', () => {
    const ranked = rankFuzzy('userservice', ['src/user/Service.java', 'src/UserService.java'], (item) => item, 2)
    expect(ranked[0].item).toBe('src/UserService.java')
  })

  it('rejects missing characters', () => {
    expect(fuzzyScore('zzz', 'CostService.java')).toBeNull()
  })

  it('treats a whitespace-only query as empty instead of producing NaN', () => {
    expect(fuzzyScore('   ', 'CostService.java')).toEqual({ score: 0, positions: [] })
  })
})

describe('word-boundary starts', () => {
  it('matches the file name instead of letters inside a directory name', () => {
    const result = fuzzyScore('main', 'src/domain/main.ts')
    expect(result!.positions).toEqual([11, 12, 13, 14])
  })

  it('still reports the greedy match when no boundary start is better', () => {
    expect(fuzzyScore('ain', 'src/domain.ts')!.positions).toEqual([7, 8, 9])
  })

  it('hits camelCase initials', () => {
    expect(fuzzyScore('sv', 'ui/UserService.java')!.positions).toEqual([7, 10])
    expect(fuzzyScore('cs', 'src/cost/CostService.java')!.positions[0]).toBeGreaterThan(2)
  })

  it('keeps the empty query a no-op', () => {
    expect(fuzzyScore('', 'a/b')).toEqual({ score: 0, positions: [] })
    expect(fuzzyPath('', 'a/b')).toEqual({ score: 0, positions: [] })
    expect(rankPaths('', ['a/b', 'c'], (item) => item, 5).map((item) => item.item)).toEqual(['a/b', 'c'])
  })

  it('ignores spaces inside the query', () => {
    expect(fuzzyScore('ma in', 'src/main.ts')!.positions).toEqual([4, 5, 6, 7])
  })
})

describe('rankPaths', () => {
  const paths = ['src/domain/main.ts', 'src/main.ts', 'docs/domain-notes.md']

  it('puts file name hits ahead of directory hits, shorter paths first on ties', () => {
    const ranked = rankPaths('main', paths, (item) => item, 5)
    expect(ranked.map((item) => item.item)).toEqual(['src/main.ts', 'src/domain/main.ts', 'docs/domain-notes.md'])
  })

  it('maps highlight positions back to the full path', () => {
    const [first, second] = rankPaths('main', paths, (item) => item, 5)
    expect(first.positions).toEqual([4, 5, 6, 7])
    expect(second.positions).toEqual([11, 12, 13, 14])
    for (const hit of [first, second]) {
      expect(hit.positions.map((index) => hit.item[index]).join('')).toBe('main')
    }
  })

  it('prefers the file name over a scattered full-path match', () => {
    const ranked = rankPaths('app', ['alpha/pipeline/pkg/x.ts', 'web/App.tsx'], (item) => item, 5)
    expect(ranked[0].item).toBe('web/App.tsx')
    expect(ranked[0].positions).toEqual([4, 5, 6])
  })

  it('falls back to the full path when the file name does not match', () => {
    const ranked = rankPaths('src/main', paths, (item) => item, 5)
    expect(ranked[0].item).toBe('src/main.ts')
    expect(ranked[0].positions).toEqual([0, 1, 2, 3, 4, 5, 6, 7])
  })

  it('drops paths that do not match and honors the limit', () => {
    expect(rankPaths('zzz', paths, (item) => item, 5)).toEqual([])
    expect(rankPaths('s', paths, (item) => item, 1)).toHaveLength(1)
  })
})
