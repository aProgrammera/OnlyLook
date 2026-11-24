import {
  Braces,
  Component,
  Database,
  File,
  FileCode2,
  FileCog,
  FileJson2,
  FileText,
  FileType2,
  Image
} from 'lucide-react'
import { extname } from '@/lib/path'

const COLORS: Record<string, string> = {
  '.java': 'var(--red)',
  '.kt': 'var(--purple)',
  '.kts': 'var(--purple)',
  '.ts': 'var(--blue-strong)',
  '.tsx': 'var(--blue-strong)',
  '.mts': 'var(--blue-strong)',
  '.js': 'var(--yellow)',
  '.jsx': 'var(--yellow)',
  '.mjs': 'var(--yellow)',
  '.vue': 'var(--green)',
  '.svelte': 'var(--red)',
  '.py': 'var(--yellow)',
  '.go': 'var(--teal)',
  '.rs': 'var(--red)',
  '.c': 'var(--blue)',
  '.h': 'var(--blue)',
  '.cpp': 'var(--blue)',
  '.cc': 'var(--blue)',
  '.hpp': 'var(--blue)',
  '.cs': 'var(--purple)',
  '.sql': 'var(--teal)',
  '.xml': 'var(--yellow)',
  '.pom': 'var(--yellow)',
  '.md': 'var(--blue)',
  '.markdown': 'var(--blue)',
  '.json': 'var(--yellow)',
  '.jsonc': 'var(--yellow)',
  '.yml': 'var(--purple)',
  '.yaml': 'var(--purple)',
  '.sh': 'var(--green)',
  '.zsh': 'var(--green)',
  '.bash': 'var(--green)',
  '.css': 'var(--blue-strong)',
  '.scss': 'var(--red)',
  '.less': 'var(--blue-strong)',
  '.html': 'var(--red)',
  '.htm': 'var(--red)',
  '.properties': 'var(--text-2)',
  '.toml': 'var(--text-2)',
  '.ini': 'var(--text-2)',
  '.png': 'var(--purple)',
  '.jpg': 'var(--purple)',
  '.jpeg': 'var(--purple)',
  '.gif': 'var(--purple)',
  '.svg': 'var(--yellow)',
  '.webp': 'var(--purple)'
}

const ICONS: Record<string, typeof FileCode2> = {
  '.java': FileCode2,
  '.kt': FileCode2,
  '.ts': FileCode2,
  '.tsx': FileCode2,
  '.js': FileCode2,
  '.jsx': FileCode2,
  '.vue': Component,
  '.svelte': Component,
  '.py': FileCode2,
  '.go': FileCode2,
  '.rs': FileCode2,
  '.c': FileCode2,
  '.cpp': FileCode2,
  '.cs': FileCode2,
  '.sql': Database,
  '.xml': Braces,
  '.json': FileJson2,
  '.yml': FileCog,
  '.yaml': FileCog,
  '.toml': FileCog,
  '.ini': FileCog,
  '.properties': FileCog,
  '.md': FileText,
  '.markdown': FileText,
  '.txt': FileText,
  '.png': Image,
  '.jpg': Image,
  '.jpeg': Image,
  '.gif': Image,
  '.svg': Image,
  '.webp': Image
}

export function FileIcon({
  name,
  size = 13,
  className = ''
}: {
  name: string
  size?: number
  className?: string
}) {
  const ext = extname(name).toLowerCase()
  const Icon = ICONS[ext] ?? (ext ? FileType2 : File)
  const color = COLORS[ext] ?? 'var(--text-3)'
  return (
    <span className={`file-icon ${className}`} style={{ color }} aria-hidden="true">
      <Icon size={size} strokeWidth={1.7} />
    </span>
  )
}
