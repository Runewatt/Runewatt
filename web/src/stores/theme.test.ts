// The app draws each theme in its own colors: a color picked before v0.9.12 to replace the theme's
// accent is ignored and dropped from storage on the next start.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, disposePinia, setActivePinia, type Pinia } from 'pinia'
import { BUILTIN_THEMES } from '@/themes/builtin'
import { useThemeStore } from './theme'

function fakeStorage(): Storage {
  const m = new Map<string, string>()
  return {
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
    clear: () => m.clear(),
    key: (i: number) => [...m.keys()][i] ?? null,
    get length() {
      return m.size
    },
  }
}

let pinia: Pinia
beforeEach(() => {
  vi.stubGlobal('localStorage', fakeStorage())
  pinia = createPinia()
  setActivePinia(pinia)
})
afterEach(() => {
  disposePinia(pinia)
  vi.unstubAllGlobals()
})

describe('a saved accent color from older versions', () => {
  it('is ignored, and removed from the saved settings', () => {
    localStorage.setItem('runewatt.theme.v1', JSON.stringify({ mode: 'dark', light: 'porcelain', dark: 'dusk', accent: '#2747D6', custom: [] }))
    const theme = useThemeStore()
    const dusk = BUILTIN_THEMES.find((t) => t.id === 'dusk')!
    expect(theme.active.id).toBe('dusk')
    expect('accent' in theme).toBe(false)
    expect(document.documentElement.style.getPropertyValue('--accent')).toBe(dusk.tokens.accent)
    expect(document.documentElement.style.getPropertyValue('--on')).toBe(dusk.tokens.on)
    const saved = JSON.parse(localStorage.getItem('runewatt.theme.v1')!)
    expect(saved).toEqual({ mode: 'dark', light: 'porcelain', dark: 'dusk', custom: [] })
  })

  it('of any shape, even a broken one, starts cleanly', () => {
    localStorage.setItem('runewatt.theme.v1', JSON.stringify({ mode: 'light', light: 'porcelain', dark: 'dusk', accent: { not: 'a color' } }))
    const theme = useThemeStore()
    expect(theme.active.id).toBe('porcelain')
    expect(JSON.parse(localStorage.getItem('runewatt.theme.v1')!).accent).toBeUndefined()
  })

  it('leaves settings without one untouched', () => {
    const before = JSON.stringify({ mode: 'light', light: 'porcelain', dark: 'dusk', custom: [] })
    localStorage.setItem('runewatt.theme.v1', before)
    useThemeStore()
    expect(localStorage.getItem('runewatt.theme.v1')).toBe(before)
  })
})
