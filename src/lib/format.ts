export function timeAgo(input: string | number | Date): string {
  const date = input instanceof Date ? input : new Date(input)
  if (Number.isNaN(date.getTime())) return ''
  const seconds = Math.round((date.getTime() - Date.now()) / 1000)
  const abs = Math.abs(seconds)
  if (abs < 45) return seconds >= 0 ? '片刻后' : '刚刚'
  if (abs < 3600) {
    const minutes = Math.round(seconds / 60)
    return minutes < 0 ? `${-minutes} 分钟前` : `${minutes} 分钟后`
  }
  if (abs < 86400) {
    const hours = Math.round(seconds / 3600)
    return hours < 0 ? `${-hours} 小时前` : `${hours} 小时后`
  }
  if (abs < 86400 * 30) {
    const days = Math.round(seconds / 86400)
    return days < 0 ? `${-days} 天前` : `${days} 天后`
  }
  return formatDate(date).slice(0, 10)
}

export function formatDate(input: string | number | Date): string {
  const date = input instanceof Date ? input : new Date(input)
  if (Number.isNaN(date.getTime())) return ''
  return new Intl.DateTimeFormat('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false
  })
    .format(date)
    .replace(/\//g, '-')
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB']
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit++
  }
  return `${value < 10 && unit > 0 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`
}

export function formatNumber(value: number): string {
  return new Intl.NumberFormat('zh-CN').format(value)
}

