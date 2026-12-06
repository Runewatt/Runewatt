import { describe, expect, it } from 'vitest'
import { HassCommandError } from '@/ha/client'
import { chooseLanguage, loadLanguage } from '@/i18n'
import de from '@/i18n/locales/de.json'
import en from '@/i18n/locales/en.json'
import demo from './demo-settings.json'
import { localize, refusalText, slug, type SettingsView } from './model'
import refusals from './refusals.json'

// The server writes its settings in English; the app translates them by key. demo-settings.json is the server's own
// view (a Rust test rewrites it when the settings change), so this keeps en.json's copy of that text in step.
const view = demo as unknown as SettingsView
const strings = en as unknown as Record<string, string>

describe("the server's settings, in the app's language", () => {
  it('has every page, section, setting, choice and startup label the server sends, word for word', () => {
    const want: Record<string, string> = {}
    for (const p of view.pages) Object.assign(want, { [`spage.${p.id}`]: p.label, [`spage.${p.id}.blurb`]: p.blurb })
    for (const s of view.settings) {
      want[`ssec.${slug(s.section)}`] = s.section
      want[`sset.${s.key}`] = s.label
      if (s.help) want[`sset.${s.key}.help`] = s.help
      if (s.kind.type === 'choice') for (const c of s.kind.choices) want[`sset.${s.key}.${c.value}`] = c.label
    }
    for (const u of view.startup) want[`sstart.${slug(u.flag)}`] = u.label
    const wrong = Object.entries(want).filter(([k, v]) => strings[k] !== v).map(([k, v]) => `${k}: ${JSON.stringify(strings[k])} ≠ ${JSON.stringify(v)}`)
    expect(wrong).toEqual([])
    expect(Object.keys(want).length).toBeGreaterThan(200)
  })

  it('has no keys for settings the server no longer has', () => {
    const keys = new Set(view.settings.map((s) => s.key))
    const pages = new Set(view.pages.map((p) => p.id))
    const sections = new Set(view.settings.map((s) => slug(s.section)))
    const stale = Object.keys(strings).filter(
      (k) =>
        (k.startsWith('sset.') && !keys.has(k.split('.')[1]!)) ||
        (k.startsWith('spage.') && !pages.has(k.split('.')[1]!)) ||
        (k.startsWith('ssec.') && !sections.has(k.slice(5))),
    )
    expect(stale).toEqual([])
  })

  it("keeps the server's text where there's no translation, as for a choice a plugin adds", () => {
    const s = view.settings.find((x) => x.kind.type === 'choice')!
    const odd: SettingsView = {
      ...view,
      pages: [{ id: 'acme', label: 'Acme', blurb: 'From a plugin.' }],
      settings: [{ ...s, key: 'acme_mode', section: 'Acme things', label: 'Acme mode', help: 'Pick one.', kind: { type: 'choice', choices: [{ value: 'x', label: 'Ex' }] } }],
      startup: [{ label: 'Config folder', value: '/srv/runewatt', flag: '--config-dir' }],
    }
    const out = localize(odd)
    expect(out.pages[0]).toEqual({ id: 'acme', label: 'Acme', blurb: 'From a plugin.' })
    expect(out.settings[0]).toMatchObject({ section: 'Acme things', label: 'Acme mode', help: 'Pick one.', kind: { choices: [{ value: 'x', label: 'Ex' }] } })
    expect(out.startup[0]).toEqual({ label: 'Config folder', value: '/srv/runewatt', flag: '--config-dir' })
    // In English the view reads as the server wrote it.
    expect(localize(view)).toEqual(view)
  })

  it("has the server's refusals word for word, and no others", () => {
    const want = Object.fromEntries(Object.entries(refusals).map(([k, v]) => [`srv.err.${k}`, v]))
    const have = Object.fromEntries(Object.entries(strings).filter(([k]) => k.startsWith('srv.err.')))
    expect(have).toEqual(want)
  })

  describe('a refused change', () => {
    // As the server sends it (settings.rs, Refusal).
    const refused = () =>
      new HassCommandError({
        code: 'invalid_format',
        message: 'Most entities: must be from 1 to 10',
        translation_key: 'srv.err.range',
        translation_placeholders: { setting: 'max_entities', label: 'Most entities', min: '1', max: '10' },
      })

    it("reads as the server's English, with the app's label for the setting", () => {
      expect(refusalText(refused())).toBe(`${strings['sset.max_entities']}: must be from 1 to 10`)
      const rule = new HassCommandError({ code: 'invalid_format', message: 'x', translation_key: 'srv.err.mqtt_user' })
      expect(refusalText(rule)).toBe(strings['srv.err.mqtt_user'])
    })

    it("keeps the server's text for a key the app doesn't know, or none", () => {
      expect(refusalText(new HassCommandError({ code: 'invalid_format', message: 'Newer: nope', translation_key: 'srv.err.from_the_future' }))).toBe('Newer: nope')
      expect(refusalText(new HassCommandError({ code: 'invalid_format', message: 'plain' }))).toBe('plain')
      expect(refusalText(new Error('boom'))).toBe('boom')
    })

    it('reads in the language picked', async () => {
      chooseLanguage('de')
      await loadLanguage('de')
      try {
        const d = de as unknown as Record<string, string>
        const why = d['srv.err.range']!.replace('{min}', '1').replace('{max}', '10')
        expect(refusalText(refused())).toBe(d['srv.err.field']!.replace('{label}', d['sset.max_entities']!).replace('{why}', why))
        expect(refusalText(refused())).not.toContain('must be')
      } finally {
        chooseLanguage('')
      }
    })
  })
})
