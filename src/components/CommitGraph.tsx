import type { GraphRow } from '@/lib/graph'

export function CommitGraph({
  row,
  maxLanes,
  selected
}: {
  row: GraphRow
  maxLanes: number
  selected: boolean
}) {
  const laneCount = Math.max(1, Math.min(maxLanes, 10))
  const spacing = laneCount > 6 ? 9 : 13
  const left = 8
  const width = Math.min(116, Math.max(28, left + laneCount * spacing + 6))
  const height = 46
  const center = height / 2
  const x = (lane: number) => left + Math.min(lane, laneCount - 1) * spacing
  const paths: Array<{ d: string; color: string; opacity: number }> = []

  for (const lane of row.before) {
    if (lane.hash === row.hash) {
      if (lane.lane !== row.lane) {
        paths.push({
          d: `M ${x(lane.lane)} 0 C ${x(lane.lane)} ${center - 8}, ${x(row.lane)} ${center - 8}, ${x(row.lane)} ${center}`,
          color: lane.color,
          opacity: 0.7
        })
      }
      continue
    }
    const after = row.after.find((item) => item.hash === lane.hash)
    if (after) {
      if (after.lane === lane.lane) {
        paths.push({
          d: `M ${x(lane.lane)} 0 L ${x(lane.lane)} ${height}`,
          color: lane.color,
          opacity: 0.72
        })
      } else {
        paths.push({
          d: `M ${x(lane.lane)} 0 C ${x(lane.lane)} ${center}, ${x(after.lane)} ${center}, ${x(after.lane)} ${height}`,
          color: lane.color,
          opacity: 0.6
        })
      }
    }
  }

  for (const parent of row.parents) {
    const startX = x(row.lane)
    const endX = x(parent.lane)
    const d =
      startX === endX
        ? `M ${startX} ${center} L ${endX} ${height}`
        : `M ${startX} ${center} C ${startX} ${center + 10}, ${endX} ${height - 10}, ${endX} ${height}`
    paths.push({ d, color: parent.color, opacity: 0.9 })
  }

  const hasIncoming = row.before.some((lane) => lane.lane === row.lane && lane.hash === row.hash)

  return (
    <svg
      className="commit-graph"
      width={width}
      height={height}
      viewBox={`0 0 ${width} ${height}`}
      aria-hidden="true"
    >
      {paths.map((path, index) => (
        <path
          key={index}
          d={path.d}
          fill="none"
          stroke={path.color}
          strokeWidth={selected ? 1.8 : 1.5}
          strokeOpacity={path.opacity}
          strokeLinecap="round"
        />
      ))}
      {hasIncoming ? (
        <line
          x1={x(row.lane)}
          y1={0}
          x2={x(row.lane)}
          y2={center}
          stroke={row.color}
          strokeWidth={selected ? 1.8 : 1.5}
          strokeOpacity={0.9}
        />
      ) : null}
      <circle
        cx={x(row.lane)}
        cy={center}
        r={selected ? 4.4 : 3.6}
        fill="var(--bg-editor)"
        stroke={row.color}
        strokeWidth={selected ? 2.2 : 1.9}
      />
    </svg>
  )
}
