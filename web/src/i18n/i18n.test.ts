import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import en from './locales/en.json'
import { LANGUAGES, chooseLanguage, chosen, common, languageChain, languageName, loadLanguage, locale, pickLanguage, readerLanguage, t } from '.'
import { stateLabel } from '@/utils/entity'
import type { HassEntity } from '@/ha/types'

const files = import.meta.glob<Record<string, string | Record<string, string>>>('./locales/*.json', { eager: true, import: 'default' })
const dictionaryFiles = import.meta.glob('../../../crates/runewatt-pkg/locales/common/*.json')
/** The placeholders of a message, across all its plural forms. */
const placeholders = (msg: string | Record<string, string>) =>
  [...new Set(Object.values(typeof msg === 'string' ? { other: msg } : msg).flatMap((s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1])))].sort()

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

describe('web app languages', () => {
  beforeEach(() => vi.stubGlobal('localStorage', fakeStorage()))
  afterEach(() => {
    chooseLanguage('')
    vi.unstubAllGlobals()
  })

  it('has the languages of the plugin common dictionary', () => {
    const dictionary = Object.keys(dictionaryFiles).map((p) => p.split('/').pop()!.replace('.json', ''))
    // In the dictionary (for plugins and the server) but not translated here yet: the app reads
    // English for them, and still asks the server for plugin text in them (readerLanguage).
    const notYet = ['hu', 'ro', 'ru']
    expect([...LANGUAGES, ...notYet].sort()).toEqual(dictionary.sort())
  })

  it('asks the server for plugin text in the language the person reads, even one the app lacks', () => {
    vi.stubGlobal('navigator', { languages: ['ru-RU', 'de'] })
    chooseLanguage('fr')
    expect(readerLanguage.value).toBe('fr')
    chooseLanguage('')
    expect(locale.value).toBe('de')
    expect(readerLanguage.value).toBe('ru-RU')
    // The real browser again, read afresh for the tests after this one.
    vi.unstubAllGlobals()
    vi.stubGlobal('localStorage', fakeStorage())
    chooseLanguage('fr')
    chooseLanguage('')
  })

  it('translates only keys English has, with the same placeholders, none blank', () => {
    // Problems are gathered and checked once: an expect per key per language takes too long.
    const problems: string[] = []
    for (const [path, msgs] of Object.entries(files)) {
      for (const [key, text] of Object.entries(msgs)) {
        if (!(key in en)) {
          problems.push(`${path}: ${key} isn't in en.json`)
          continue
        }
        if ((typeof text === 'string' ? [text] : Object.values(text)).some((form) => !form.trim())) problems.push(`${path}: ${key} is blank`)
        if (typeof text !== 'string' && !text.other) problems.push(`${path}: ${key} needs an "other" form`)
        const want = placeholders(en[key as keyof typeof en]).join(', ')
        const got = placeholders(text).join(', ')
        if (got !== want) problems.push(`${path}: ${key} has placeholders [${got}], English has [${want}]`)
      }
    }
    expect(problems).toEqual([])
  })

  it('falls back the way the server does', () => {
    expect(languageChain('zh-TW')).toEqual(['zh-TW', 'zh-Hant', 'zh'])
    expect(languageChain('zh')).toEqual(['zh-Hans', 'zh'])
    expect(languageChain('pt-AO')).toEqual(['pt-AO', 'pt-PT', 'pt'])
    expect(languageChain('pt-BR')).toEqual(['pt-BR', 'pt'])
    expect(languageChain('nn')).toEqual(['nn', 'nb'])
    expect(languageChain('de_CH')).toEqual(['de-CH', 'de'])
  })

  it('picks the first language it has, in order of preference', () => {
    expect(pickLanguage(['hu', 'de-AT', 'fr'])).toBe('de')
    expect(pickLanguage(['en-GB', 'de'])).toBe('en')
    expect(pickLanguage(['zh-HK'])).toBe('zh-Hant')
    expect(pickLanguage(['pt-MZ'])).toBe('pt-PT')
    expect(pickLanguage(['no'])).toBe('nb')
    expect(pickLanguage(['hu'])).toBe('en')
  })

  it('shows the picked language, and the browser’s again when unpicked', async () => {
    expect(locale.value).toBe('en')
    expect(t('nav.settings')).toBe('Settings')
    chooseLanguage('de')
    await loadLanguage('de')
    await nextTick()
    expect(chosen.value).toBe('de')
    expect(localStorage.getItem('runewatt.language')).toBe('"de"')
    expect(t('nav.settings')).toBe('Einstellungen')
    expect(t('nav.new_count', { count: 3 })).toBe('3 neu')
    chooseLanguage('')
    expect(localStorage.getItem('runewatt.language')).toBeNull()
    expect(t('nav.settings')).toBe('Settings')
  })

  it('reads state words from the plugin common dictionary', async () => {
    const e = (entity_id: string, state: string, attributes: Record<string, unknown> = {}) =>
      ({ entity_id, state, attributes, last_changed: '', last_updated: '', context: { id: '' } }) as unknown as HassEntity
    const shown = () => [
      stateLabel(e('lock.front', 'locked')),
      stateLabel(e('binary_sensor.door', 'on', { device_class: 'door' })),
      stateLabel(e('cover.blind', 'open', { current_position: 30 })),
      stateLabel(e('climate.hall', 'heat', { temperature: 21 })),
      stateLabel(e('person.sam', 'not_home')),
      stateLabel(e('scene.movie', 'scening')),
      stateLabel(e('vacuum.robot', 'some_new_state')),
    ]
    expect(shown()).toEqual(['Locked', 'Open', '30% open', 'Heat to 21°', 'Away', 'Scene', 'Some new state'])
    expect(common('time.minutes', { count: 2 })).toBe('2 minutes')
    expect(common('state')).toBeUndefined()
    expect(common('state.nothing_like_it')).toBeUndefined()
    chooseLanguage('de')
    await loadLanguage('de')
    expect(shown()).toEqual(['Verriegelt', 'Offen', '30 % offen', 'Heizen auf 21°', 'Abwesend', 'Szene', 'Some new state'])
  })

  it('names each language in itself', () => {
    expect(languageName('de')).toBe('Deutsch')
    expect(languageName('fr')).toBe('Français')
    expect(languageName('xx-invalid-')).toBe('xx-invalid-')
  })
})
