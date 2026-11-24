import { describe, expect, it } from 'vitest'
import type { GitCommit } from '@shared/types'
import { buildGraph } from '@/lib/graph'

function commit(hash: string, parents: string[]): GitCommit {
  return {
    hash,
    shortHash: hash.slice(0, 7),
    parents,
    author: 'Ada',
    authorEmail: 'ada@example.com',
    date: '2026-11-17T10:00:00+08:00',
    subject: hash,
    refs: []
  }
}

describe('buildGraph', () => {
  it('keeps a linear history in one lane', () => {
    const graph = buildGraph([commit('c', ['b']), commit('b', ['a']), commit('a', [])])
    expect(graph.maxLanes).toBe(1)
    expect(graph.rows.map((row) => row.lane)).toEqual([0, 0, 0])
    expect(graph.rows[0].hash).toBe('c')
    expect(graph.rows[0].parents[0].lane).toBe(0)
  })

  it('draws merge parents into separate lanes', () => {
    const graph = buildGraph([
      commit('m', ['a', 'b']),
      commit('a', ['root']),
      commit('b', ['root']),
      commit('root', [])
    ])
    expect(graph.maxLanes).toBe(2)
    expect(graph.rows[0].parents).toHaveLength(2)
    expect(graph.rows[0].parents[0].lane).not.toBe(graph.rows[0].parents[1].lane)
    expect(graph.rows[3].hash).toBe('root')
  })
})
