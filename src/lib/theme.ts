export type Theme = 'dark' | 'light'

const THEME_KEY = 'glance:theme'

export function loadTheme(): Theme {
  try {
    const raw = localStorage.getItem(THEME_KEY)
    if (!raw) return 'dark'
    return raw.replace(/^"|"$/g, '') === 'light' ? 'light' : 'dark'
  } catch {
    return 'dark'
  }
}

export function applyTheme(theme: Theme): void {
  document.documentElement.dataset.theme = theme
}
