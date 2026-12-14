// Fonts carried by theme packs: a theme's pack faces are loaded under a per-theme family that its
// font stacks name first, and anything missing or failing leaves the built-in face showing.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { checkFaces, checkPackFaces, loadFaces, loadPackFaces, resetPackFaces, type PackFace } from './packFonts'
import { dashboardFaceFamily } from '@/dashboards/theme'
import { FONT_STACKS, faceFamily, fontVars, themeVars } from './apply'
import { validateTheme, type Theme } from './schema'
import { checkPackThemes } from '@/stores/theme'

const tokens = {
  bg: '#e9e2d0', surface: '#f6f1e4', 'surface-2': '#ece5d3', 'surface-3': '#ddd4bd', ink: '#26221b', 'ink-muted': '#5a5244',
  line: '#b9ad92', accent: '#a2430c', 'accent-ink': '#ffffff', on: '#2f6b2a', warn: '#8a5a00', danger: '#a3241c', glow: '#f0a030',
}
const theme = (font: unknown): Theme => {
  const r = validateTheme({ id: 'panel', name: 'Panel', scheme: 'light', tokens, font })
  if (!r.ok) throw new Error(r.errors.join('; '))
  return r.theme
}
const ID = 'a'.repeat(64)
const ID2 = 'b'.repeat(64)
const face = (over: Partial<PackFace> = {}): PackFace => ({ family: 'Panel Sans', weight: '100 900', style: 'normal', font_id: ID, ...over })

describe('pack faces in a theme', () => {
  it('validates font.faces', () => {
    expect(theme({ display: 'wide', faces: { display: 'Panel Sans', numbers: 'Panel Mono' } }).font).toEqual({
      display: 'wide', faces: { display: 'Panel Sans', numbers: 'Panel Mono' },
    })
    const bad = (faces: unknown) => validateTheme({ id: 'panel', name: 'Panel', scheme: 'light', tokens, font: { faces } })
    for (const name of ["X'; } body { display: none", 'url(x)', '', 'Trailing ', 'a'.repeat(41), 7]) {
      const r = bad({ display: name })
      expect(r.ok).toBe(false)
      if (!r.ok) expect(r.errors).toContain('font.faces.display must be a font family name: letters, numbers, single spaces and dashes, up to 40 characters.')
    }
    expect(bad('Panel Sans').ok).toBe(false)
    const unknown = bad({ heading: 'Panel Sans' })
    expect(unknown.ok && unknown.warnings).toEqual(['font.faces.heading is not a known setting and was ignored.'])
  })

  it('puts the pack face before the built-in choice it falls back to', () => {
    const v = fontVars(theme({ display: 'pixel', body: 'hyperlegible', faces: { body: 'Panel Sans', numbers: 'Panel Mono' } }))
    expect(v['--font-display']).toBe(FONT_STACKS.pixel)
    expect(v['--font-body']).toBe(`'Runewatt panel Panel Sans', ${FONT_STACKS.hyperlegible}`)
    expect(v['--font-num']).toBe(`'Runewatt panel Panel Mono', ${FONT_STACKS.pixel}`)
    expect(v['--num-size-adjust']).toBe('none')
    // Numbers follow the display face, pack or built-in.
    const d = fontVars(theme({ display: 'wide', faces: { display: 'Panel Sans' } }))
    expect(d['--font-display']).toBe(`'Runewatt panel Panel Sans', ${FONT_STACKS.wide}`)
    expect(d['--font-num']).toBe(d['--font-display'])
    const plain = fontVars(theme({ display: 'pixel' }))
    expect([plain['--font-num'], plain['--num-size-adjust']]).toEqual([FONT_STACKS.pixel, 'cap-height 0.8'])
    expect(faceFamily('panel', 'Panel Sans')).toBe('Runewatt panel Panel Sans')
  })

  it('sets captions in a mono face only when the theme names one', () => {
    // No mono face: the variable is cleared, so code tags fall back to the caption face.
    expect(fontVars(theme({ display: 'wide' }))['--font-mono']).toBe('initial')
    expect(themeVars(theme({ body: 'grotesk' }))['--label-font']).toBe(FONT_STACKS.grotesk)
    // A built-in mono choice, or a pack face before the plain mono stack.
    expect(fontVars(theme({ mono: 'typewriter' }))['--font-mono']).toBe(FONT_STACKS.typewriter)
    const v = themeVars(theme({ body: 'grotesk', faces: { mono: 'Panel Mono' } }))
    expect(v['--font-mono']).toBe(`'Runewatt panel Panel Mono', ${FONT_STACKS.mono}`)
    // Captions take it unless labels.font picks another face.
    expect(v['--label-font']).toBe(v['--font-mono'])
    const r = validateTheme({ id: 'panel', name: 'Panel', scheme: 'light', tokens, font: { mono: 'mono' }, labels: { font: 'body' } })
    expect(r.ok && themeVars(r.theme)['--label-font']).toBe(FONT_STACKS.hyperlegible)
    // labels.font "mono" without a mono face keeps the body face.
    const none = validateTheme({ id: 'panel', name: 'Panel', scheme: 'light', tokens, labels: { font: 'mono' } })
    expect(none.ok && themeVars(none.theme)['--label-font']).toBe(FONT_STACKS.hyperlegible)
    expect(validateTheme({ id: 'panel', name: 'Panel', scheme: 'light', tokens, font: { mono: 'courier' } }).ok).toBe(false)
    expect(theme({ faces: { mono: 'Panel Mono' } }).font).toEqual({ faces: { mono: 'Panel Mono' } })
  })

  it('keeps only well-formed faces the theme uses', () => {
    const t = theme({ faces: { display: 'Panel Sans' } })
    const list = [face(), face({ family: 'Other' }), face({ weight: 'bold' }), face({ font_id: '../x' }), { ...face(), style: 'oblique' }, null, 'x']
    expect(checkPackFaces(list, t)).toEqual([face()])
    expect(checkPackFaces('nope', t)).toEqual([])
    const packs = checkPackThemes([{ pack_id: 'p', pack_name: 'P', theme: t, fonts: list }, { pack_id: 'p', pack_name: 'P', theme: { ...t, id: 'plain' } }])
    expect(packs.map((p) => p.fonts)).toEqual([[face()], undefined])
  })
})

describe('loading pack faces', () => {
  const added: FontFace[] = []
  let fail = false
  class FakeFontFace {
    status = 'unloaded'
    constructor(
      public family: string,
      public source: ArrayBuffer,
      public descriptors: FontFaceDescriptors,
    ) {}
    load() {
      if (fail) return Promise.reject(new Error('OTS parsing error'))
      this.status = 'loaded'
      return Promise.resolve(this)
    }
  }
  beforeEach(() => {
    resetPackFaces()
    added.length = 0
    fail = false
    vi.stubGlobal('FontFace', FakeFontFace)
    Object.defineProperty(document, 'fonts', { configurable: true, value: { add: (f: FontFace) => added.push(f) } })
  })
  afterEach(() => vi.unstubAllGlobals())

  it('adds the faces a theme uses, once, under its own family', async () => {
    const t = theme({ display: 'wide', faces: { display: 'Panel Sans' } })
    const fetchFont = vi.fn(async () => new Uint8Array([119, 79, 70, 50]).buffer)
    expect(await loadPackFaces(t, [face(), face({ family: 'Unused', font_id: ID2 })], fetchFont)).toEqual([true])
    expect(fetchFont).toHaveBeenCalledTimes(1)
    expect(fetchFont).toHaveBeenCalledWith(ID)
    const f = added[0] as unknown as FakeFontFace
    expect([f.family, f.descriptors.weight, f.descriptors.style]).toEqual(['Runewatt panel Panel Sans', '100 900', 'normal'])
    expect(new Uint8Array(f.source)).toEqual(new Uint8Array([119, 79, 70, 50]))
    // Already in the document: not fetched or added again.
    expect(await loadPackFaces(t, [face()], fetchFont)).toEqual([true])
    expect([fetchFont.mock.calls.length, added.length]).toEqual([1, 1])
  })

  it('falls back to the built-in face when the font is out of reach or broken, and tries again later', async () => {
    const t = theme({ display: 'wide', faces: { display: 'Panel Sans' } })
    const offline = vi.fn(async () => null)
    expect(await loadPackFaces(t, [face()], offline)).toEqual([false])
    const throws = vi.fn(async () => {
      throw new Error('not_found')
    })
    expect(await loadPackFaces(t, [face()], throws)).toEqual([false])
    fail = true
    const broken = vi.fn(async () => new ArrayBuffer(8))
    expect(await loadPackFaces(t, [face()], broken)).toEqual([false])
    expect(added).toEqual([])
    // The stack still ends in the theme's built-in choice.
    expect(fontVars(t)['--font-display']?.endsWith(FONT_STACKS.wide)).toBe(true)
    fail = false
    expect(await loadPackFaces(t, [face()], broken)).toEqual([true])
    expect(added).toHaveLength(1)
  })

  it("loads a dashboard theme's faces under the dashboard theme's own family", async () => {
    const fetchFont = vi.fn(async () => new ArrayBuffer(8))
    const list = [face(), face({ family: 'Unused', font_id: ID2 })]
    expect(checkFaces(list, ['Panel Sans'])).toEqual([face()])
    expect(await loadFaces(list, ['Panel Sans'], (f) => dashboardFaceFamily('panel', f), fetchFont)).toEqual([true])
    expect((added[0] as unknown as FakeFontFace).family).toBe('Runewatt dashboard panel Panel Sans')
    // The app theme of the same id keeps a separate family.
    expect(await loadPackFaces(theme({ faces: { display: 'Panel Sans' } }), [face()], fetchFont)).toEqual([true])
    expect(added.map((f) => (f as unknown as FakeFontFace).family)).toEqual(['Runewatt dashboard panel Panel Sans', 'Runewatt panel Panel Sans'])
  })

  it('does nothing where the browser has no FontFace', async () => {
    vi.stubGlobal('FontFace', undefined)
    const fetchFont = vi.fn(async () => new ArrayBuffer(8))
    expect(await loadPackFaces(theme({ faces: { display: 'Panel Sans' } }), [face()], fetchFont)).toEqual([])
    expect(fetchFont).not.toHaveBeenCalled()
  })
})
