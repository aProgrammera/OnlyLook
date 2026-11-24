import { createRoot } from 'react-dom/client'
import '@fontsource/jetbrains-mono/latin-400.css'
import './styles/tokens.css'
import './styles/base.css'
import './styles/app.css'
import App from './App'
import { isMac } from './lib/platform'
import { applyTheme, loadTheme } from './lib/theme'
import { setOpenLocationHandler } from './lib/editorBridge'
import { useEditorStore } from './store/editor'

document.documentElement.dataset.os = isMac ? 'mac' : 'windows'
applyTheme(loadTheme())

setOpenLocationHandler((path, line, column, endLine, endColumn) => {
  useEditorStore.getState().openFile(path, {
    line,
    column,
    endLine,
    endColumn,
    pin: true,
    fromNavigation: true
  })
})

const container = document.getElementById('root')
if (container) createRoot(container).render(<App />)
