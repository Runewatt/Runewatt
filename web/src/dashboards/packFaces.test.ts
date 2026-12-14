import { describe, expect, it } from 'vitest'
import { faceValue, facesPack, packFamilies, packFonts, setFace, themeFaces, type PackFonts } from './packFaces'
import type { DashboardTheme } from './types'

const face = (family: string, n: number, weight = '400') => ({ family, weight, style: 'normal' as const, font_id: String(n).repeat(64).slice(0, 64) })
const lists: PackFonts[] = [
  { pack_id: 'p.night', fonts: [face('Antonio', 1), face('Space Grotesk', 2)] },
  { pack_id: 'p.night', fonts: [face('Antonio', 1), face('IBM Plex Mono', 3)] },
  { pack_id: 'p.hana', fonts: [face('Nunito', 4, '200 1000')] },
]
const theme = (type: DashboardTheme['type'] = {}): DashboardTheme => ({ format: 1, id: 'mine', name: 'Mine', scheme: 'dark', palette: {}, type })

describe('pack faces', () => {
  it("gathers a pack's fonts from all its themes, each file once", () => {
    expect(packFonts('p.night', lists).map((f) => f.family)).toEqual(['Antonio', 'Space Grotesk', 'IBM Plex Mono'])
    expect(packFamilies('p.night', lists)).toEqual(['Antonio', 'IBM Plex Mono', 'Space Grotesk'])
    expect(packFamilies('p.none', lists)).toEqual([])
  })

  it('finds the pack a theme of your own takes its faces from, and only the files it names', () => {
    const t = theme({ faces: { display: 'Antonio', mono: 'IBM Plex Mono' } })
    expect(facesPack(t, lists)).toBe('p.night')
    expect(themeFaces(t, lists).map((f) => f.family)).toEqual(['Antonio', 'IBM Plex Mono'])
    // A family no installed pack carries loads nothing, and neither does a theme without faces.
    expect(themeFaces(theme({ faces: { body: 'Comic Neue' } }), lists)).toEqual([])
    expect(facesPack(theme(), lists)).toBeNull()
  })

  it('sets a slot to a built-in face or a pack font, keeping the built-in behind it', () => {
    const t = theme({ display: 'serif' })
    expect([faceValue(t, 'display'), faceValue(t, 'body'), faceValue(t, 'numbers'), faceValue(t, 'mono')]).toEqual(['b:serif', 'b:hyperlegible', '', ''])
    setFace(t, 'display', 'p:Antonio')
    setFace(t, 'numbers', 'p:Antonio')
    setFace(t, 'mono', 'b:mono')
    expect(t.type).toEqual({ display: 'serif', mono: 'mono', faces: { display: 'Antonio', numbers: 'Antonio' } })
    expect(faceValue(t, 'display')).toBe('p:Antonio')
    setFace(t, 'display', 'b:system')
    setFace(t, 'numbers', '')
    setFace(t, 'mono', '')
    expect(t.type).toEqual({ display: 'system' })
    // Only the built-in choices are taken.
    setFace(t, 'body', 'b:papyrus')
    expect(t.type?.body).toBeUndefined()
  })
})
