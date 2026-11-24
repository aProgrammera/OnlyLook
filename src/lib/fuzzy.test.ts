import { describe, expect, it } from 'vitest'
import { fuzzyScore, rankFuzzy } from '@shared/fuzzy'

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
})
