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

/** 目标里第 i 个字符是否处在单词边界：开头、分隔符之后、驼峰的大写字母。 */
function isBoundary(target: string, i: number): boolean {
  if (i === 0) return true
  const prev = target[i - 1]
  if (SEPARATORS.has(prev)) return true
  return isUpper(target[i]) && isLower(prev)
}

// 备选起点数量上限：只对已经确认匹配的目标枚举，控制每次按键的总开销。
const MAX_START_CANDIDATES = 8

/** 从 from 开始贪心匹配并打分；q 是已转小写并去掉空格的查询。 */
function scan(q: string, t: string, target: string, from: number): FuzzyResult | null {
  let searchFrom = from
  const positions: number[] = []
  let score = 0

  for (let qi = 0; qi < q.length; qi++) {
    const found = t.indexOf(q[qi], searchFrom)
    if (found === -1) return null
    const previous = positions.length ? positions[positions.length - 1] : -1
    positions.push(found)

    let charScore = 12
    if (found === 0) charScore += 18
    else {
      const prev = target[found - 1]
      if (SEPARATORS.has(prev)) charScore += 16
      else if (isUpper(target[found]) && isLower(prev)) charScore += 12
      else if (isDigit(target[found]) && !isDigit(prev)) charScore += 6
    }
    if (qi > 0 && previous === found - 1) charScore += 10
    if (qi === 0 && found === 0) charScore += 8

    // 首字符的间隔按到目标开头算，这样从后面的单词边界起头不会白占便宜。
    const gap = found - (qi === 0 ? 0 : searchFrom)
    charScore -= Math.min(gap, 8)

    score += charScore
    searchFrom = found + 1
  }

  const compactness = q.length / Math.max(1, positions[positions.length - 1] - positions[0] + 1)
  score += Math.round(compactness * 20)
  score -= Math.floor(target.length / 60)

  return { score, positions }
}

/**
 * A compact fzf-style scorer. It rewards matches at path/camel boundaries and
 * consecutive runs, while keeping the result deterministic for equal scores.
 *
 * 先做一次贪心匹配判断是否命中（绝大多数目标在这一步被排除），命中后再从最多
 * MAX_START_CANDIDATES 个单词边界起点重新匹配，取得分最高的一个：
 * 查 `main` 时 `src/domain/main.ts` 应当匹配文件名里的 main，而不是 domain 里的 "main"。
 */
export function fuzzyScore(query: string, target: string): FuzzyResult | null {
  if (!query) return { score: 0, positions: [] }
  const q = query.toLowerCase().replaceAll(' ', '')
  if (!q.trim()) return { score: 0, positions: [] }
  const t = target.toLowerCase()
  if (q.length > t.length) return null

  let best = scan(q, t, target, 0)
  if (!best) return null

  let tried = 0
  for (
    let start = t.indexOf(q[0], best.positions[0] + 1);
    start !== -1 && tried < MAX_START_CANDIDATES;
    start = t.indexOf(q[0], start + 1)
  ) {
    if (!isBoundary(target, start)) continue
    tried++
    const candidate = scan(q, t, target, start)
    if (candidate && candidate.score > best.score) best = candidate
  }
  return best
}

interface Hit<T> {
  item: T
  score: number
  positions: number[]
  order: number
  length: number
}

/** 只保留排名前 limit 的命中；几十万条候选每次按键都要排序，没必要全量排。 */
function createTop<T>(limit: number, before: (a: Hit<T>, b: Hit<T>) => number) {
  const top: Array<Hit<T>> = []
  return {
    push(hit: Hit<T>): void {
      if (top.length >= limit && before(hit, top[top.length - 1]) >= 0) return
      let low = 0
      let high = top.length
      while (low < high) {
        const mid = (low + high) >> 1
        if (before(hit, top[mid]) < 0) high = mid
        else low = mid + 1
      }
      top.splice(low, 0, hit)
      if (top.length > limit) top.pop()
    },
    result: () => top.map(({ item, score, positions }) => ({ item, score, positions }))
  }
}

export function rankFuzzy<T>(
  query: string,
  items: T[],
  key: (item: T) => string,
  limit: number
): Array<{ item: T; score: number; positions: number[] }> {
  const top = createTop<T>(limit, (x, y) => y.score - x.score || x.order - y.order)
  for (let i = 0; i < items.length; i++) {
    const result = fuzzyScore(query, key(items[i]))
    if (result) top.push({ item: items[i], score: result.score, positions: result.positions, order: i, length: 0 })
  }
  return top.result()
}

// 文件名命中的加分，让 `main` 优先出现在文件名为 main.* 的路径上。
const FILENAME_BONUS = 30

function fileNameStart(path: string): number {
  return Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')) + 1
}

/** 路径同时对完整路径和文件名打分；取较高者，文件名上的 positions 换算回完整路径的下标。 */
export function fuzzyPath(query: string, path: string): FuzzyResult | null {
  const full = fuzzyScore(query, path)
  // 文件名是路径的后缀，路径都不匹配则文件名也不可能匹配。
  if (!full || !query.trim()) return full
  const offset = fileNameStart(path)
  if (offset === 0) return { score: full.score + FILENAME_BONUS, positions: full.positions }
  const name = fuzzyScore(query, path.slice(offset))
  if (!name) return full
  const score = name.score + FILENAME_BONUS
  if (score <= full.score) return full
  return { score, positions: name.positions.map((position) => position + offset) }
}

export function rankPaths<T>(
  query: string,
  items: T[],
  key: (item: T) => string,
  limit: number
): Array<{ item: T; score: number; positions: number[] }> {
  if (!query.trim()) {
    return items.slice(0, limit).map((item) => ({ item, score: 0, positions: [] }))
  }
  const top = createTop<T>(
    limit,
    (x, y) => y.score - x.score || x.length - y.length || x.order - y.order
  )
  for (let i = 0; i < items.length; i++) {
    const path = key(items[i])
    const result = fuzzyPath(query, path)
    if (result) {
      top.push({ item: items[i], score: result.score, positions: result.positions, order: i, length: path.length })
    }
  }
  return top.result()
}
