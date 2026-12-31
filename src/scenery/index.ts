import views from './views.json'
import type { LibrarySceneryOption } from '../ui/library'

// Vite resolves URLs at build time. Only the selected URL becomes an image request.
const urls = import.meta.glob<string>('./*.webp', { eager: true, query: '?url', import: 'default' })
export const sceneryOptions: readonly LibrarySceneryOption[] = views.map(({ id, name, credit }) => ({
  id, name, credit, imageSrc: urls[`./${id}.webp`] ?? null
}))

const preference = 'carbon.desktop.still.v1'
export function readScenery(): string | null {
  let stored: string | null
  try { stored = localStorage.getItem(preference) } catch { return null }
  if (stored === null) return 'tuscany-villas'
  return views.some(view => view.id === stored) ? stored : null
}

export function chooseScenery(id: string | null): string | null {
  const next = views.some(view => view.id === id) ? id : null
  try { localStorage.setItem(preference, next ?? '') } catch { /* Session-only choice. */ }
  return next
}
