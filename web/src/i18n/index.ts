// The web app's own text, in the language picked under Settings › Appearance, or the browser's.
//
// Each language is one flat JSON file in ./locales, keyed like `nav.home`. English is built in;
// the others load when first wanted. A key a language doesn't have reads the next language in its
// chain (`pt-PT`, then `pt`), then English, so a page can be translated a piece at a time. A value
// is a string with `{name}` placeholders, or a plural object (`{"one": …, "other": …}`, CLDR
// categories) chosen by the `count` argument. Adding a language is adding its file
// (docs/localization.md, "The web app").
import { computed, reactive, ref, watchEffect } from 'vue'
import en from './locales/en.json'
import { loadJSON, saveJSON } from '@/utils/storage'

export type Plural = Partial<Record<Intl.LDMLPluralRule, string>> & { other: string }
export type Messages = Record<string, string | Plural>
export type Key = keyof typeof en

const loaders = import.meta.glob<Messages>(['./locales/*.json', '!./locales/en.json'], { import: 'default' })
const pathOf = (lang: string) => `./locales/${lang}.json`

/** Languages the web app has text in: English, then the rest by code. */
export const LANGUAGES: string[] = ['en', ...Object.keys(loaders).map((p) => p.slice('./locales/'.length, -'.json'.length)).sort()]

const STORE_KEY = 'runewatt.language'
/** The language picked in Appearance, or '' to follow the browser. */
export const chosen = ref<string>(loadJSON(STORE_KEY, ''))
const loaded = reactive<Record<string, Messages>>({ en })

export function chooseLanguage(lang: string) {
  chosen.value = lang
  saveJSON(STORE_KEY, lang || null)
}

/**
 * The languages to try for a tag, most specific first, as the server's language_chain does, but
 * without English unless the tag is English: `zh-TW` → `zh-TW`, `zh-Hant`, `zh`; `pt-AO` →
 * `pt-AO`, `pt-PT`, `pt`; `nn` → `nn`, `nb`.
 */
export function languageChain(tag: string): string[] {
  const parts = tag.replace(/_/g, '-').split('-').filter(Boolean)
  if (!parts.length) return []
  parts[0] = parts[0]!.toLowerCase()
  const out: string[] = []
  for (let n = parts.length; n > 0; n--) out.push(parts.slice(0, n).join('-'))
  const [base] = parts
  const rest = parts.slice(1).map((p) => p.toUpperCase())
  if (base === 'zh' && !rest.some((p) => p === 'HANS' || p === 'HANT')) {
    out.splice(out.length - 1, 0, rest.some((p) => ['TW', 'HK', 'MO'].includes(p)) ? 'zh-Hant' : 'zh-Hans')
  }
  if (base === 'pt' && rest.length && !rest.includes('BR') && !rest.includes('PT')) out.splice(out.length - 1, 0, 'pt-PT')
  if (base === 'no' || base === 'nn') out.push('nb')
  return out.map((l) => l.replace(/^zh-hans/i, 'zh-Hans').replace(/^zh-hant/i, 'zh-Hant'))
}

/** The first language the app has, for a list of tags in order of preference. */
export function pickLanguage(wanted: readonly string[]): string {
  for (const tag of wanted) for (const l of languageChain(tag)) if (LANGUAGES.includes(l)) return l
  return 'en'
}

function browserLanguages(): readonly string[] {
  if (typeof navigator === 'undefined') return []
  return navigator.languages?.length ? navigator.languages : [navigator.language]
}

/** The language the app is shown in. */
export const locale = computed(() => pickLanguage(chosen.value ? [chosen.value] : browserLanguages()))
/** The language the browser alone would pick. */
export const browserLocale = computed(() => pickLanguage(browserLanguages()))

/** Loads a language's text (and the languages it falls back to). */
export async function loadLanguage(lang: string): Promise<void> {
  await Promise.all(
    [lang, ...languageChain(lang)].filter((l) => !loaded[l] && loaders[pathOf(l)]).map(async (l) => {
      loaded[l] = await loaders[pathOf(l)]!()
    }),
  )
}

/** Keeps the current language loaded and `<html lang>` in step with it. */
export function startI18n() {
  watchEffect(() => {
    const l = locale.value
    void loadLanguage(l)
    document.documentElement.lang = l
  })
}

function format(text: string, args?: Record<string, string | number>): string {
  return args ? text.replace(/\{(\w+)\}/g, (m, name: string) => (name in args ? String(args[name]) : m)) : text
}

/** The text for `key` in the current language. */
export function t(key: Key, args?: Record<string, string | number>): string {
  const lang = locale.value
  for (const l of [...languageChain(lang), 'en']) {
    const msg = loaded[l]?.[key]
    if (msg === undefined) continue
    if (typeof msg === 'string') return format(msg, args)
    const rule = new Intl.PluralRules(l).select(Number(args?.count ?? 0))
    return format(msg[rule] ?? msg.other, args)
  }
  return key
}

/** A language's name in that language ("Deutsch", "Français"), for the picker. */
export function languageName(lang: string): string {
  try {
    const name = new Intl.DisplayNames([lang], { type: 'language' }).of(lang) ?? lang
    return name.charAt(0).toLocaleUpperCase(lang) + name.slice(1)
  } catch {
    return lang
  }
}
