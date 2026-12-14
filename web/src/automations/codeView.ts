// The editors' code views: the same document as JSON or as YAML, edited as text. What's typed
// goes into the document as soon as it parses; while it doesn't, the editor keeps the last good
// version, shows where the mistake is, and won't save or go back to the visual view.
import { ref, watch, type Ref } from 'vue'
import { parseDocument, stringify } from 'yaml'
import { t } from '@/i18n'
import { pretty } from './model'

export type EditorView = 'visual' | 'text' | 'yaml'

/** A mistake in the text, with where it is (1-based) when that's known. */
export interface CodeError {
  message: string
  line?: number
  col?: number
}

type Doc = Record<string, unknown>

/** The document as YAML. Text that older YAML readers would take for something else ("on",
 *  "07:00:00") is quoted, so it reads back the same anywhere. */
export function toYaml(doc: unknown): string {
  return stringify(doc, { lineWidth: 0, version: '1.1' })
}

/** Throws unless `v` is made of what JSON has: text, finite numbers, true/false, null, lists
 *  and mappings. */
function plain(v: unknown): void {
  if (v === null || typeof v === 'string' || typeof v === 'boolean') return
  if (typeof v === 'number') {
    if (!Number.isFinite(v)) throw new Error(t('code.not_plain'))
    return
  }
  if (Array.isArray(v)) return v.forEach(plain)
  if (typeof v === 'object' && Object.getPrototypeOf(v) === Object.prototype) return Object.values(v as Doc).forEach(plain)
  throw new Error(t('code.not_plain'))
}

/** A mapping read from YAML, or what's wrong with the text. */
export function fromYaml(src: string): { value: Doc } | { error: CodeError } {
  const doc = parseDocument(src, { uniqueKeys: true })
  const bad = doc.errors[0] ?? doc.warnings.find((w) => w.code === 'TAG_RESOLVE_FAILED')
  if (bad) {
    const message = bad.message.split('\n')[0]!.replace(/ at line \d+, column \d+:?$/, '')
    const at = bad.linePos?.[0]
    return { error: { message, line: at?.line, col: at?.col } }
  }
  try {
    const value: unknown = doc.toJS({ maxAliasCount: 100 })
    if (!value || typeof value !== 'object' || Array.isArray(value)) return { error: { message: t('code.not_mapping'), line: 1, col: 1 } }
    plain(value)
    return { value: value as Doc }
  } catch (e) {
    return { error: { message: e instanceof Error ? e.message : String(e) } }
  }
}

/** A mapping read from JSON, or what's wrong with the text. */
export function fromJson(src: string): { value: Doc } | { error: CodeError } {
  try {
    const value: unknown = JSON.parse(src)
    if (!value || typeof value !== 'object' || Array.isArray(value)) return { error: { message: t('code.not_mapping') } }
    return { value: value as Doc }
  } catch (e) {
    return { error: { message: e instanceof Error ? e.message : String(e) } }
  }
}

/** The text of `doc` in a code view. */
export function format(view: EditorView, doc: unknown): string {
  return view === 'yaml' ? toYaml(doc) : pretty(doc)
}

/**
 * An editor's view switch and code text. `take` turns a parsed mapping into the document (it
 * drops what the editor keeps elsewhere, like the id); `refuse` is told why a switch can't happen.
 */
export function useCodeView<T>(doc: Ref<T>, take: (parsed: Doc) => T, refuse: (why: string) => void) {
  const view = ref<EditorView>('visual')
  const text = ref('')
  const error = ref<CodeError | null>(null)
  // The document as the text last set it, so a change from elsewhere (loading, saving) shows.
  let mine: unknown = null

  watch(doc, (d) => {
    if (d === mine) return
    error.value = null
    if (view.value !== 'visual') text.value = format(view.value, d)
  })

  /** Switch views: refused while the text has a mistake, so nothing typed is lost. */
  function show(next: EditorView): boolean {
    if (next === view.value) return true
    if (error.value) {
      refuse(t('code.fix_first', { format: view.value === 'yaml' ? 'YAML' : 'JSON' }))
      return false
    }
    view.value = next
    if (next !== 'visual') text.value = format(next, doc.value)
    return true
  }

  function edit(src: string) {
    text.value = src
    const r = view.value === 'yaml' ? fromYaml(src) : fromJson(src)
    if ('error' in r) {
      error.value = r.error
      return
    }
    error.value = null
    doc.value = take(r.value)
    mine = doc.value
  }

  return { view, text, error, show, edit }
}
