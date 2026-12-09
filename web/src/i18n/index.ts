// The web app's own text, in the language picked under Settings › Appearance, or the browser's.
//
// Each language is one flat JSON file in ./locales, keyed like `nav.home`. English is built in;
// the others load when first wanted. A key a language doesn't have reads the next language in its
// chain (`pt-PT`, then `pt`), then English, so a page can be translated a piece at a time. A value
// is a string with `{name}` placeholders, or a plural object (`{"one": …, "other": …}`, CLDR
// categories) chosen by the `count` argument. Adding a language is adding its file
// (docs/localization.md, "The web app").
//
// Words the plugin common dictionary already has (states like Locked or Away) come from it,
// through `common('state.locked')`, so they're translated once for plugins and the app alike.
import { computed, reactive, ref, watchEffect } from 'vue'
import en from './locales/en.json'
import commonEn from '../../../crates/runewatt-pkg/locales/common/en.json'
import { loadJSON, saveJSON } from '@/utils/storage'

export type Plural = Partial<Record<Intl.LDMLPluralRule, string>> & { other: string }
export type Messages = Record<string, string | Plural>
export type Key = keyof typeof en
type Tree = { [key: string]: string | Plural | Tree }

const loaders = import.meta.glob<Messages>(['./locales/*.json', '!./locales/en.json'], { import: 'default' })
const pathOf = (lang: string) => `./locales/${lang}.json`
const commonLoaders = import.meta.glob<Tree>(
  ['../../../crates/runewatt-pkg/locales/common/*.json', '!../../../crates/runewatt-pkg/locales/common/en.json'],
  { import: 'default' },
)
const commonPathOf = (lang: string) => `../../../crates/runewatt-pkg/locales/common/${lang}.json`

/** Languages the web app has text in: English, then the rest by code. */
export const LANGUAGES: string[] = ['en', ...Object.keys(loaders).map((p) => p.slice('./locales/'.length, -'.json'.length)).sort()]

const STORE_KEY = 'runewatt.language'
/** The language picked in Appearance, or '' to follow the browser. */
export const chosen = ref<string>(loadJSON(STORE_KEY, ''))
const loaded = reactive<Record<string, Messages>>({ en })
const commonLoaded = reactive<Record<string, Tree>>({ en: commonEn as unknown as Tree })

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
  // A stand-in navigator (a test's, or an old webview's) can leave these undefined, or throw
  // when they're read from it.
  try {
    const list: readonly unknown[] = navigator.languages?.length ? navigator.languages : [navigator.language]
    return list.filter((l): l is string => typeof l === 'string' && !!l)
  } catch {
    return []
  }
}

/** The language the app is shown in. */
export const locale = computed(() => pickLanguage(chosen.value ? [chosen.value] : browserLanguages()))
/**
 * The language the person reads, for text the server translates (plugins, the common dictionary):
 * the one picked, else the browser's first, even one the app itself doesn't have yet.
 */
export const readerLanguage = computed(() => chosen.value || browserLanguages()[0] || locale.value)
/** The language the browser alone would pick. */
export const browserLocale = computed(() => pickLanguage(browserLanguages()))

/** Loads a language's text (and the languages it falls back to). */
export async function loadLanguage(lang: string): Promise<void> {
  const chain = [lang, ...languageChain(lang)]
  await Promise.all([
    ...chain.filter((l) => !loaded[l] && loaders[pathOf(l)]).map(async (l) => {
      loaded[l] = await loaders[pathOf(l)]!()
    }),
    ...chain.filter((l) => !commonLoaded[l] && commonLoaders[commonPathOf(l)]).map(async (l) => {
      commonLoaded[l] = await commonLoaders[commonPathOf(l)]!()
    }),
  ])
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

function render(lang: string, msg: string | Plural, args?: Record<string, string | number>): string {
  if (typeof msg === 'string') return format(msg, args)
  const rule = new Intl.PluralRules(lang).select(Number(args?.count ?? 0))
  return format(msg[rule] ?? msg.other, args)
}

/** The text for `key` in the current language. */
export function t(key: Key, args?: Record<string, string | number>): string {
  for (const l of [...languageChain(locale.value), 'en']) {
    const msg = loaded[l]?.[key]
    if (msg !== undefined) return render(l, msg, args)
  }
  return key
}

/**
 * The text for a key made at run time (from something the server sent), or `fallback` when no language has it:
 * text the server writes in English, translated here a piece at a time.
 */
export function tOr(key: string, fallback: string, args?: Record<string, string | number>): string {
  for (const l of [...languageChain(locale.value), 'en']) {
    const msg = loaded[l]?.[key]
    if (msg !== undefined) return render(l, msg, args)
  }
  return fallback
}

/** A number in the app's language ("21.5", "21,5"), with exactly `digits` decimals when given. */
export function num(x: number, digits?: number): string {
  return x.toLocaleString(locale.value, digits === undefined ? undefined : { minimumFractionDigits: digits, maximumFractionDigits: digits })
}

/** A translated sentence split around its `{link}` (or another slot), so a page can render text, link, text. */
export function aroundLink(text: string, slot = 'link'): [string, string] {
  const at = text.indexOf(`{${slot}}`)
  return at < 0 ? [text, ''] : [text.slice(0, at), text.slice(at + slot.length + 2)]
}

/** A translated sentence cut at its `{slots}`, in the language's order, so a page can render each slot its own way. */
export function slotted(text: string): { text: string; slot?: string }[] {
  const out: { text: string; slot?: string }[] = []
  let last = 0
  for (const m of text.matchAll(/\{(\w+)\}/g)) {
    if (m.index > last) out.push({ text: text.slice(last, m.index) })
    out.push({ text: m[0], slot: m[1] })
    last = m.index + m[0].length
  }
  if (last < text.length) out.push({ text: text.slice(last) })
  return out
}

/** A phrase from the plugin common dictionary (`state.locked`) in the current language, or undefined when it has none. */
export function common(path: string, args?: Record<string, string | number>): string | undefined {
  for (const l of [...languageChain(locale.value), 'en']) {
    let v: string | Plural | Tree | undefined = commonLoaded[l]
    for (const part of path.split('.')) v = v && typeof v === 'object' ? (v as Tree)[part] : undefined
    if (typeof v === 'string' || (v && typeof v.other === 'string')) return render(l, v as string | Plural, args)
  }
  return undefined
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
