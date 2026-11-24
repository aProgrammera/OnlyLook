export interface FuzzyResult {
  score: number
  positions: number[]
}

const SEPARATORS = new Set(['/', '\\', '.', '-', '_', ' ', ':', '@'])

function isUpper(ch: string): boolean {
  return ch >= 'A' && ch <= 'Z'
}

function isLower(ch: string): boolean {
  return ch >= 'a' && ch <= 'z'
}

function isDigit(ch: string): boolean {
  return ch >= '0' && ch <= '9'
}

/**
 * A compact fzf-style scorer. It rewards matches at path/camel boundaries and
 * consecutive runs, while keeping the result deterministic for equal scores.
 */
export function fuzzyScore(query: string, target: string): FuzzyResult | null {
  if (!query) return { score: 0, positions: [] }
  const q = query.toLowerCase()
  const t = target.toLowerCase()
  if (q.length > t.length) return null

  let searchFrom = 0
  const positions: number[] = []
  let score = 0

  for (let qi = 0; qi < q.length; qi++) {
    const ch = q[qi]
    if (ch === ' ') {
      searchFrom = Math.max(searchFrom, 0)
      continue
    }
    let found = -1
    for (let ti = searchFrom; ti < t.length; ti++) {
      if (t[ti] === ch) {
        found = ti
        break
      }
    }
    if (found === -1) return null
    positions.push(found)

    let charScore = 12
    if (found === 0) charScore += 18
    else {
      const prev = target[found - 1]
      if (SEPARATORS.has(prev)) charScore += 16
      else if (isUpper(target[found]) && isLower(prev)) charScore += 12
      else if (isDigit(target[found]) && !isDigit(prev)) charScore += 6
    }
    if (qi > 0 && positions[qi - 1] === found - 1) charScore += 10
    if (qi === 0 && found === 0) charScore += 8

    const gap = found - searchFrom
    charScore -= Math.min(gap, 8)

    score += charScore
    searchFrom = found + 1
  }

  const compactness = q.length / Math.max(1, positions[positions.length - 1] - positions[0] + 1)
  score += Math.round(compactness * 20)
  score -= Math.floor(target.length / 60)

  return { score, positions }
}

export function rankFuzzy<T>(
  query: string,
  items: T[],
  key: (item: T) => string,
  limit: number
): Array<{ item: T; score: number; positions: number[] }> {
  const scored: Array<{ item: T; score: number; positions: number[]; order: number }> = []
  for (let i = 0; i < items.length; i++) {
    const result = fuzzyScore(query, key(items[i]))
    if (result) scored.push({ item: items[i], score: result.score, positions: result.positions, order: i })
  }
  scored.sort((a, b) => b.score - a.score || a.order - b.order)
  return scored.slice(0, limit).map(({ item, score, positions }) => ({ item, score, positions }))
}
