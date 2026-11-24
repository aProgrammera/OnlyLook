import type { GitCommit } from '@shared/types'

export const LANE_COLORS = [
  'var(--graph-1)',
  'var(--graph-2)',
  'var(--graph-3)',
  'var(--graph-4)',
  'var(--graph-5)',
  'var(--graph-6)',
  'var(--graph-7)',
  'var(--graph-8)',
  'var(--graph-9)',
  'var(--graph-10)'
]

export interface GraphLane {
  hash: string
  lane: number
  color: string
}

export interface GraphRow {
  hash: string
  lane: number
  color: string
  before: GraphLane[]
  after: GraphLane[]
  parents: Array<{ lane: number; color: string }>
  maxLanes: number
}

export interface GraphResult {
  rows: GraphRow[]
  maxLanes: number
}

function hashColor(hash: string): string {
  let value = 0
  for (let i = 0; i < Math.min(hash.length, 12); i++) {
    value = (value * 31 + hash.charCodeAt(i)) >>> 0
  }
  return LANE_COLORS[value % LANE_COLORS.length]
}

export function buildGraph(commits: GitCommit[]): GraphResult {
  const lanes: string[] = []
  const rows: GraphRow[] = []
  let maxLanes = 1

  for (const commit of commits) {
    let lane = lanes.indexOf(commit.hash)
    if (lane === -1) {
      lane = lanes.length
      lanes.push(commit.hash)
    }
    const before = lanes.map((hash, index) => ({ hash, lane: index, color: hashColor(hash) }))
    maxLanes = Math.max(maxLanes, before.length)

    const after = lanes.filter((hash) => hash !== commit.hash)
    const parents: Array<{ lane: number; color: string }> = []
    for (let i = 0; i < commit.parents.length; i++) {
      const parent = commit.parents[i]
      let parentLane = after.indexOf(parent)
      if (parentLane === -1) {
        const insertAt = Math.min(after.length, lane + (i === 0 ? 0 : i))
        after.splice(insertAt, 0, parent)
        parentLane = insertAt
      }
      parents.push({ lane: parentLane, color: hashColor(parent) })
    }
    maxLanes = Math.max(maxLanes, after.length)
    rows.push({
      hash: commit.hash,
      lane,
      color: hashColor(commit.hash),
      before,
      after: after.map((hash, index) => ({ hash, lane: index, color: hashColor(hash) })),
      parents,
      maxLanes: 0
    })
    lanes.splice(0, lanes.length, ...after)
  }

  for (const row of rows) row.maxLanes = maxLanes
  return { rows, maxLanes }
}
