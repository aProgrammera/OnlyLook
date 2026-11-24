import type { GitBlameLine } from '@shared/types'

export interface BlameEntry {
  line: number
  hash: string
  shortHash: string
  author: string
  time: string
  date: string
  summary: string
  uncommitted: boolean
}

let currentPath: string | null = null
let entries = new Map<number, BlameEntry>()
let hintsRefresher: (() => void) | null = null
let lineHandler: ((line: number) => void) | null = null

function charWidth(char: string): number {
  const code = char.codePointAt(0) ?? 0
  return (code >= 0x1100 && code <= 0x115f) ||
    (code >= 0x2e80 && code <= 0xa4cf) ||
    (code >= 0xac00 && code <= 0xd7a3) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xfe30 && code <= 0xfe6f) ||
    (code >= 0xff00 && code <= 0xff60) ||
    (code >= 0xffe0 && code <= 0xffe6)
    ? 2
    : 1
}

function displayWidth(text: string): number {
  let width = 0
  for (const char of text) width += charWidth(char)
  return width
}

function truncateWidth(text: string, max: number): string {
  if (displayWidth(text) <= max) return text
  let out = ''
  let width = 0
  for (const char of text) {
    const next = charWidth(char)
    if (width + next > max - 1) break
    out += char
    width += next
  }
  return `${out}…`
}

function padWidth(text: string, width: number): string {
  return text + ' '.repeat(Math.max(0, width - displayWidth(text)))
}

const AUTHOR_WIDTH = 8
const TIME_WIDTH = 4
const LABEL_WIDTH = AUTHOR_WIDTH + 1 + TIME_WIDTH

function compactTime(input: string): string {
  const date = new Date(input)
  if (Number.isNaN(date.getTime())) return ''
  const minutes = Math.floor((Date.now() - date.getTime()) / 60000)
  if (minutes < 1) return '刚刚'
  if (minutes < 60) return `${minutes}分`
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return `${hours}时`
  const days = Math.floor(hours / 24)
  if (days < 30) return `${days}天`
  const months = Math.floor(days / 30)
  if (months < 12) return `${months}月`
  return `${date.getFullYear()}`
}

/** 固定宽度的行首标注，等宽字体下保证代码列对齐。 */
export function blameLabel(entry: BlameEntry): string {
  const author = padWidth(truncateWidth(entry.author || '?', AUTHOR_WIDTH), AUTHOR_WIDTH)
  const time = truncateWidth(entry.time, TIME_WIDTH)
  return padWidth(`${author} ${time}`, LABEL_WIDTH)
}

export function blameMarkdown(entry: BlameEntry): string {
  if (entry.uncommitted) {
    return '**未提交的修改**\n\n这些行还没有进入任何一次提交。'
  }
  const date = new Date(entry.date)
  const stamp = Number.isNaN(date.getTime()) ? entry.date : date.toLocaleString('zh-CN')
  return `**${entry.author}** · ${stamp}\n\n${entry.summary || '（无提交信息）'}\n\n\`${entry.shortHash}\`\n\n---\n单击标注查看这一行的历史`
}

export function setBlameData(path: string | null, lines: GitBlameLine[]): void {
  currentPath = path
  entries = new Map()
  for (const line of lines) {
    const uncommitted = !line.hash || /^0+$/.test(line.hash)
    entries.set(line.line, {
      line: line.line,
      hash: line.hash,
      shortHash: line.shortHash,
      author: uncommitted ? '未提交' : line.author,
      time: uncommitted ? '' : compactTime(line.date),
      date: line.date,
      summary: line.summary,
      uncommitted
    })
  }
  hintsRefresher?.()
}

export function blamePath(): string | null {
  return currentPath
}

export function blameAt(line: number): BlameEntry | null {
  return entries.get(line) ?? null
}

export function setBlameHintsRefresher(refresher: (() => void) | null): void {
  hintsRefresher = refresher
}

export function setLineHistoryHandler(handler: ((line: number) => void) | null): void {
  lineHandler = handler
}

export function openLineHistory(line: number): void {
  lineHandler?.(line)
}