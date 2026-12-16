<script setup lang="ts">
import { computed, nextTick, ref, toRaw, watch } from 'vue'
import { locale, t } from '@/i18n'
import type { ConfigChoice, ConfigSecrets, JsonSchema, PluginSetup } from '@/plugins/types'
import Icon from '../Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { humanize, isAdvanced, orderedKeys } from './configFields'
import SetupGuide from './SetupGuide.vue'
import { vBusy } from '@/composables/busy'

// A form generated from a plugin's config JSON Schema (flat: docs/plugins.md): text, numbers,
// switches and choices; lists, one box per item with Add and Remove; `multiline` text; and passwords, which are never
// sent back (the server only says whether each is set, and an empty box keeps it). So are the
// other fields the server treats as secrets (`secrets` names them all), lists of keys among
// them. A list of objects (one entry per device: address, user, password) is a group of fields
// per entry with Add and Remove; an entry's saved password is kept while its address and user
// stay as they were, as the server does. `deprecated` settings, kept so an older version's
// settings still load, are shown only while they hold something, and always saved as they
// are. The server validates again before restarting the plugin, so this is a convenience, not
// the check. `found` are addresses Runewatt heard this plugin's devices at: offered under an
// address field (`host`, `*_host`, `hosts`, `*_hosts`) until one is in it, and only where they
// fit the field's `pattern` (an IP address isn't offered for a Bluetooth address). Fields come in the
// plugin's order, tuning ones (poll intervals, timeouts, `x-advanced`) last under a collapsed
// "Advanced" toggle (configFields.ts). The settings a plugin's `setup.help_fields` names get a
// "How to get this" disclosure with its setup steps and links (SetupGuide.vue).
const props = defineProps<{ schema: JsonSchema; value: Record<string, unknown>; secrets?: ConfigSecrets; found?: string[]; choices?: Record<string, ConfigChoice[]>; busy?: boolean; saving?: boolean; setup?: PluginSetup
  /** Leave out the form's own Save: the sheet around it saves the form with everything else. */
  bare?: boolean }>()
// `draft` reports the form as typed, so setup links can use an address before it is saved.
const emit = defineEmits<{ save: [config: Record<string, unknown>]; draft: [config: Record<string, unknown>] }>()

type Kind = 'choice' | 'switch' | 'number' | 'text' | 'multiline' | 'secret' | 'lines' | 'entries'
type Entry = Record<string, unknown>

function kindOf(key: string, p: JsonSchema): Kind {
  if (p.enum) return 'choice'
  if (p.type === 'boolean') return 'switch'
  if (p.type === 'number' || p.type === 'integer') return 'number'
  if (p.type === 'array') return p.items?.type === 'object' ? 'entries' : 'lines'
  if (p.format === 'password' || isSecret(key, p)) return 'secret'
  if (p.format === 'multiline') return 'multiline'
  return 'text'
}

/** Never sent back by the server: a password, a list of them, or a field it names in `secrets`. */
function isSecret(key: string, p: JsonSchema): boolean {
  if (p.items?.type === 'object') return false
  return p.format === 'password' || p.items?.format === 'password' || (!!props.secrets && key in props.secrets)
}

/** Whether the server has the secret setting `key` saved. */
function savedSecret(key: string): boolean {
  return props.secrets?.[key] === true
}

/** An entry's field: what kind of box, and whether it's a secret the server keeps. */
function subKind(name: string, p: JsonSchema): Kind {
  if (p.format === 'password' || /(password|passwd|secret|token|key|credential)/i.test(name)) return 'secret'
  const k = kindOf(name, p)
  return k === 'lines' || k === 'entries' || k === 'multiline' ? 'text' : k
}

function subfields(p: JsonSchema) {
  const item = p.items ?? {}
  return Object.entries(item.properties ?? {}).map(([key, q]) => ({ key, p: q, kind: subKind(key, q), label: label(key, q), required: item.required?.includes(key) ?? false }))
}

/** An entry's fields that tell it apart for keeping its saved secrets: its required non-secret ones. */
function idFields(p: JsonSchema): string[] {
  return subfields(p).filter((f) => f.required && f.kind !== 'secret').map((f) => f.key)
}

/** Per entry as loaded: which secrets were saved, and what it was told apart by then. */
const loadedEntry = new WeakMap<Entry, { saved: Set<string>; ids: Record<string, unknown> }>()
const entryIds = new WeakMap<Entry, number>()
let nextEntryId = 0
// Entries come back from the draft as reactive proxies; the maps hold the objects behind them.
function entryKey(e: Entry): number {
  const raw = toRaw(e)
  if (!entryIds.has(raw)) entryIds.set(raw, nextEntryId++)
  return entryIds.get(raw)!
}

/** Whether the server will keep an entry's saved secret `field`: saved, and the entry still the same one. */
function entrySaved(p: JsonSchema, e: Entry, field: string): boolean {
  const l = loadedEntry.get(toRaw(e))
  return !!l && l.saved.has(field) && idFields(p).every((k) => e[k] === l.ids[k])
}

function blankEntry(p: JsonSchema): Entry {
  const e: Entry = {}
  for (const f of subfields(p)) e[f.key] = f.kind === 'secret' ? '' : (f.p.default ?? (f.kind === 'switch' ? false : ''))
  return e
}

function entries(key: string): Entry[] {
  const v = draft.value[key]
  return Array.isArray(v) ? (v as Entry[]) : []
}

function addEntry(key: string, p: JsonSchema, fill?: Record<string, string>) {
  draft.value[key] = [...entries(key), { ...blankEntry(p), ...fill }]
}

function removeEntry(key: string, i: number) {
  draft.value[key] = entries(key).filter((_, k) => k !== i)
}

function entryTitle(f: { label: string; p: JsonSchema }, i: number): string {
  return t('cf.entry', { name: f.p.items?.title?.trim() || f.label, n: i + 1 })
}

/** The field an entry's address goes in, for offering found addresses. */
function addressField(p: JsonSchema): string | undefined {
  return ['address', 'host'].find((k) => p.items?.properties?.[k])
}

/** Whether a setting the plugin keeps only for older saved settings still holds something. */
function holdsValue(key: string, p: JsonSchema): boolean {
  if (savedSecret(key)) return true
  const v = props.value[key]
  if (v === undefined || v === null || v === '') return false
  if (Array.isArray(v)) return v.length > 0
  return p.default === undefined || JSON.stringify(v) !== JSON.stringify(p.default)
}

function numeric(p: JsonSchema): boolean {
  return p.items?.type === 'number' || p.items?.type === 'integer'
}

/** A list's items as typed, blanks left out. */
function lines(v: unknown): string[] {
  return (Array.isArray(v) ? v.map((x) => String(x ?? '')) : String(v ?? '').split('\n')).map((l) => l.trim()).filter(Boolean)
}

/** A list's boxes in the draft, blank ones included while they're being filled in. */
function items(key: string): string[] {
  const v = draft.value[key]
  return Array.isArray(v) ? (v as string[]) : []
}

const listEl = ref<HTMLElement[]>([])
async function focusItem(key: string, i: number) {
  await nextTick()
  listEl.value.find((el) => el.dataset.testid === `cfg-${key}-${i}`)?.focus()
}

function addItem(key: string, at = items(key).length) {
  const list = [...items(key)]
  list.splice(at, 0, '')
  draft.value[key] = list
  void focusItem(key, at)
}

function removeItem(key: string, i: number) {
  draft.value[key] = items(key).filter((_, k) => k !== i)
}

/** Several lines pasted into one box become one item each. */
function pasteItems(key: string, i: number, event: ClipboardEvent) {
  const text = event.clipboardData?.getData('text') ?? ''
  const pasted = lines(text)
  if (pasted.length < 2) return
  event.preventDefault()
  const list = [...items(key)]
  const here = String(list[i] ?? '').trim()
  list.splice(i, 1, ...(here ? [here] : []), ...pasted)
  draft.value[key] = list
}

/** Enter in a box starts the next item, Backspace in an empty one removes it. */
function itemKey(key: string, i: number, event: KeyboardEvent, max?: number) {
  if (event.key === 'Enter') {
    event.preventDefault()
    if (max === undefined || items(key).length < max) addItem(key, i + 1)
  } else if (event.key === 'Backspace' && items(key)[i] === '' && items(key).length > 1) {
    event.preventDefault()
    removeItem(key, i)
    void focusItem(key, Math.max(0, i - 1))
  }
}

function shown(key: string, p: JsonSchema, v: unknown): unknown {
  const k = kindOf(key, p)
  const value = v ?? p.default
  if (k === 'entries') {
    const saved = props.secrets?.[key]
    const ids = idFields(p)
    return (Array.isArray(value) ? value : []).map((raw, i) => {
      const e = blankEntry(p)
      for (const f of subfields(p)) if (f.kind !== 'secret' && raw && typeof raw === 'object' && f.key in raw) e[f.key] = (raw as Entry)[f.key]
      const flags = Array.isArray(saved) ? saved[i] : undefined
      loadedEntry.set(e, { saved: new Set(Object.entries(flags ?? {}).filter(([, on]) => on).map(([f]) => f)), ids: Object.fromEntries(ids.map((k) => [k, e[k]])) })
      return e
    })
  }
  if (k === 'secret') return ''
  if (k === 'lines') return Array.isArray(value) ? value.map((x) => String(x)) : []
  return value ?? (k === 'switch' ? false : '')
}

const draft = ref<Record<string, unknown>>({})
/** The form as last loaded, to tell whether anything was changed since. */
const loaded = ref('')
const dirty = computed(() => JSON.stringify(draft.value) !== loaded.value)
watch(
  () => props.value,
  (v) => {
    const out: Record<string, unknown> = {}
    for (const [k, p] of Object.entries(props.schema.properties ?? {})) out[k] = shown(k, p, v[k])
    draft.value = out
    loaded.value = JSON.stringify(out)
  },
  { immediate: true, deep: true },
)
watch(draft, (d) => emit('draft', { ...d }), { immediate: true, deep: true })

const fields = computed(() => {
  const all = orderedKeys(props.schema).map((key) => {
    const p = props.schema.properties![key]!
    const required = props.schema.required?.includes(key) ?? false
    // Kept only for settings an older version saved: out of sight once empty, still sent back.
    const hidden = !!p.deprecated && !required && !holdsValue(key, p)
    return { key, p, label: label(key, p), kind: kindOf(key, p), secret: isSecret(key, p), required, advanced: isAdvanced(key, p, required), hidden }
  })
  // A form of only tuning settings has nothing to tuck them under.
  if (all.every((f) => f.advanced)) for (const f of all) f.advanced = false
  return [...all.filter((f) => !f.advanced), ...all.filter((f) => f.advanced)]
})
const firstAdvanced = computed(() => fields.value.find((f) => f.advanced && !f.hidden)?.key)

const UNIT_TEXT = { seconds: 'cf.unit_seconds', minutes: 'cf.unit_minutes', milliseconds: 'cf.unit_milliseconds', hours: 'cf.unit_hours' } as const

function label(key: string, p: JsonSchema): string {
  return p.title?.trim() || humanize(key, (unit) => (unit in UNIT_TEXT ? t(UNIT_TEXT[unit as keyof typeof UNIT_TEXT]) : unit))
}

function numberProblem(p: JsonSchema, v: unknown): string | null {
  const n = Number(v)
  if (Number.isNaN(n)) return t('cf.nan')
  if (p.type === 'integer' && !Number.isInteger(n)) return t('cf.whole')
  if (p.minimum !== undefined && n < p.minimum) return t('cf.min', { n: p.minimum.toLocaleString(locale.value) })
  if (p.maximum !== undefined && n > p.maximum) return t('cf.max', { n: p.maximum.toLocaleString(locale.value) })
  return null
}

function empty(v: unknown): boolean {
  return v === '' || v === undefined || v === null
}

/** The first problem in a list of entries: a required field left empty, or a bad number. */
function entriesProblem(key: string, p: JsonSchema, required: boolean): string | null {
  const list = entries(key).filter((e) => !blank(p, e))
  if (!list.length) return required ? t('cf.required') : null
  for (const [i, e] of entries(key).entries()) {
    if (blank(p, e)) continue
    const entry = entryTitle({ label: label(key, p), p }, i)
    const missing = subfields(p).filter((f) => f.required && empty(e[f.key]) && !(f.kind === 'secret' && entrySaved(p, e, f.key)))
    if (missing.length) return t('cf.entry_needs', { entry, fields: missing.map((f) => f.label).join(', ') })
    for (const f of subfields(p)) {
      const bad = f.kind === 'number' && !empty(e[f.key]) ? numberProblem(f.p, e[f.key]) : null
      if (bad) return `${entry}, ${f.label}: ${bad}`
    }
  }
  return null
}

/** An entry with nothing typed in it and no saved secret: left out when saving. */
function blank(p: JsonSchema, e: Entry): boolean {
  return subfields(p).every((f) => (f.kind === 'switch' ? e[f.key] === (f.p.default ?? false) : f.kind === 'secret' ? empty(e[f.key]) && !entrySaved(p, e, f.key) : empty(e[f.key]) || (f.p.default !== undefined && e[f.key] === f.p.default)))
}

function problem(key: string, p: JsonSchema, kind: Kind, required: boolean): string | null {
  const v = draft.value[key]
  if (kind === 'entries') return entriesProblem(key, p, required)
  const unset = v === '' || v === undefined || v === null || (kind === 'lines' && lines(v).length === 0)
  if (unset) return required && !(isSecret(key, p) && savedSecret(key)) ? t('cf.required') : null
  if (kind === 'number') return numberProblem(p, v)
  if (kind === 'lines' && numeric(p)) {
    const whole = p.items?.type === 'integer'
    const bad = items(key).map((l) => String(l ?? '').trim()).findIndex((l) => l !== '' && (Number.isNaN(Number(l)) || (whole && !Number.isInteger(Number(l)))))
    if (bad >= 0) return t(whole ? 'cf.item_whole' : 'cf.item_num', { n: bad + 1 })
  }
  return null
}
const problems = computed(() => Object.fromEntries(fields.value.map((f) => [f.key, problem(f.key, f.p, f.kind, f.required)])))
const valid = computed(() => Object.values(problems.value).every((x) => !x))
// An empty required setting isn't an error to shout under the field: its help (how to get
// the value) stays, and the Save button says what's still needed.
const errors = computed(() => Object.fromEntries(fields.value.map((f) => [f.key, problems.value[f.key] === t('cf.required') ? null : problems.value[f.key]])))
const stillNeeded = computed(() => fields.value.filter((f) => problems.value[f.key] === t('cf.required')).map((f) => f.label))
const advancedOpen = ref(false)
const helpFields = computed(() => new Set(props.setup?.help_fields ?? []))
const helpOpen = ref<string | null>(null)
// A problem in a tucked-away setting opens the group, so it is never hidden.
const showAdvanced = computed(() => advancedOpen.value || fields.value.some((f) => f.advanced && problems.value[f.key]))

/** Found addresses not yet in an address field (or in an entry's, for a list of entries). */
function offers(key: string, kind: Kind, p?: JsonSchema): string[] {
  const at = kind === 'entries' && p ? addressField(p) : undefined
  const list = kind === 'text' ? /(^|_)host$/.test(key) : kind === 'lines' ? /(^|_)hosts$/.test(key) : !!at
  if (!list || !props.found?.length) return []
  const have = new Set(at ? entries(key).map((e) => String(e[at] ?? '').trim()) : lines(draft.value[key]))
  // An address field with a pattern (a Bluetooth address) takes only addresses that fit it.
  const fits = at && p ? fitsPattern(p.items?.properties?.[at]?.pattern) : () => true
  return props.found.filter((a) => !have.has(a) && fits(a))
}

function fitsPattern(pattern: string | undefined): (a: string) => boolean {
  if (!pattern) return () => true
  try {
    const re = new RegExp(pattern)
    return (a) => re.test(a)
  } catch {
    return () => true
  }
}
function use(key: string, kind: Kind, address: string, p?: JsonSchema) {
  const at = kind === 'entries' && p ? addressField(p) : undefined
  if (at && p) return addEntry(key, p, { [at]: address })
  draft.value[key] = kind === 'lines' ? [...lines(draft.value[key]), address] : address
}

function choices(key: string, p: JsonSchema): ConfigChoice[] {
  if (isSecret(key, p) || p.enum || p.readOnly || !['text', 'lines'].includes(kindOf(key, p)) || numeric(p)) return []
  const seen = new Set<string>()
  return (props.choices?.[key] ?? []).slice(0, 64).filter(c => {
    if (typeof c?.value !== 'string' || typeof c.label !== 'string' || !c.value.trim() || !c.label.trim() || c.value.length > 512 || c.label.length > 160 || /[\u0000-\u001f\u007f]/.test(c.value) || seen.has(c.value)) return false
    seen.add(c.value); return true
  })
}

function choose(key: string, p: JsonSchema, event: Event) {
  const select = event.target as HTMLSelectElement
  const choice = choices(key, p).find(c => c.value === select.value)
  if (choice && !(kindOf(key, p) === 'lines' && lines(draft.value[key]).includes(choice.value))) use(key, kindOf(key, p), choice.value)
  select.value = ''
}

function selectedChoice(key: string, p: JsonSchema): ConfigChoice | undefined {
  return kindOf(key, p) === 'text' ? choices(key, p).find(c => c.value === draft.value[key]) : undefined
}

function describedBy(key: string, p: JsonSchema, kind: Kind): string | undefined {
  const ids = [help(key, p, kind) ? `cfg-${key}-help` : '', errors.value[key] ? `cfg-${key}-err` : ''].filter(Boolean)
  return ids.length ? ids.join(' ') : undefined
}

function help(key: string, p: JsonSchema, kind: Kind): string {
  const d = p.description ?? ''
  const saved = isSecret(key, p) && savedSecret(key)
  if (kind === 'lines') return saved ? (d ? `${d} ${t('cf.saved_items')}` : t('cf.saved_items')) : d
  if (saved) return d ? `${d} ${t('cf.saved')}` : t('cf.saved')
  return d
}

/** The settings to send, as `save` would. */
function collect(): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const { key, p, kind, secret } of fields.value) {
    const v = draft.value[key]
    if (kind === 'entries') {
      out[key] = entries(key)
        .filter((e) => !blank(p, e))
        .map((e) => {
          const o: Entry = {}
          for (const f of subfields(p)) {
            const x = typeof e[f.key] === 'string' ? (e[f.key] as string).trim() : e[f.key]
            // An empty secret is left out: the server keeps the saved one for the same entry.
            if (f.kind !== 'switch' && empty(x)) continue
            o[f.key] = f.kind === 'number' ? Number(x) : f.kind === 'secret' ? e[f.key] : x
          }
          return o
        })
      continue
    }
    if (kind === 'lines') {
      const list = numeric(p) ? lines(v).map(Number) : lines(v)
      // An empty list of secrets keeps the saved one, which was never shown.
      if (!(secret && list.length === 0)) out[key] = list
      continue
    }
    if (v === '' || v === undefined) continue
    out[key] = kind === 'number' ? Number(v) : v
  }
  return out
}
function save() {
  emit('save', collect())
}
defineExpose({ collect, valid, dirty })
</script>

<template>
  <form class="cfg" @submit.prevent="save">
    <template v-for="f in fields" :key="f.key">
    <div v-if="f.key === firstAdvanced" class="adv-row">
      <button type="button" class="adv" :aria-expanded="showAdvanced" data-testid="cfg-advanced" @click="advancedOpen = !showAdvanced">
        <Icon name="chevron" :size="16" class="chev" :class="{ open: showAdvanced }" />{{ t('cf.advanced') }}
      </button>
      <NewPip id="plugin-settings-order" />
    </div>
    <template v-if="!f.hidden && (!f.advanced || showAdvanced)">
    <div v-if="f.kind === 'switch'" class="field">
      <label class="switch">
        <input data-1p-ignore v-model="draft[f.key]" type="checkbox" role="switch" :data-testid="`cfg-${f.key}`" :aria-describedby="describedBy(f.key, f.p, f.kind)" />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        <span class="lbl">{{ f.label }}</span>
      </label>
      <span v-if="help(f.key, f.p, f.kind)" :id="`cfg-${f.key}-help`" class="help">{{ help(f.key, f.p, f.kind) }}</span>
      <span v-if="errors[f.key]" :id="`cfg-${f.key}-err`" class="help err">{{ errors[f.key] }}</span>
    </div>
    <fieldset v-else-if="f.kind === 'entries'" class="field entries" :data-testid="`cfg-${f.key}`" :aria-describedby="describedBy(f.key, f.p, f.kind)">
      <legend class="lbl">{{ f.label }}<span v-if="f.required" aria-hidden="true"> *</span><NewPip id="device-lists" /></legend>
      <span v-if="help(f.key, f.p, f.kind)" :id="`cfg-${f.key}-help`" class="help">{{ help(f.key, f.p, f.kind) }}</span>
      <div v-for="(e, i) in entries(f.key)" :key="entryKey(e)" class="entry" :data-testid="`cfg-${f.key}-${i}`">
        <div class="entry-head">
          <span class="lbl">{{ entryTitle(f, i) }}</span>
          <button type="button" class="chip" :data-testid="`cfg-${f.key}-${i}-remove`" :aria-label="t('cf.remove_entry', { entry: entryTitle(f, i) })" @click="removeEntry(f.key, i)">{{ t('cf.remove') }}</button>
        </div>
        <template v-for="sf in subfields(f.p)" :key="sf.key">
          <label v-if="sf.kind === 'switch'" class="switch">
            <input data-1p-ignore v-model="e[sf.key]" type="checkbox" role="switch" :data-testid="`cfg-${f.key}-${i}-${sf.key}`" />
            <span class="track" aria-hidden="true"><span class="thumb"></span></span>
            <span class="lbl">{{ sf.label }}</span>
          </label>
          <label v-else class="field">
            <span class="lbl">{{ sf.label }}<span v-if="sf.required" aria-hidden="true"> *</span></span>
            <select data-1p-ignore v-if="sf.kind === 'choice'" v-model="e[sf.key]" class="input" :data-testid="`cfg-${f.key}-${i}-${sf.key}`">
              <option v-for="o in sf.p.enum" :key="String(o)" :value="o">{{ sf.p['x-enum-labels']?.[String(o)] ?? o }}</option>
            </select>
            <input data-1p-ignore
              v-else
              v-model="e[sf.key]"
              class="input"
              :type="sf.kind === 'number' ? 'number' : sf.kind === 'secret' ? 'password' : 'text'"
              autocomplete="off"
              spellcheck="false"
              :placeholder="sf.kind === 'secret' && entrySaved(f.p, e, sf.key) ? '••••••••' : undefined"
              :min="sf.p.minimum"
              :max="sf.p.maximum"
              :step="sf.p.type === 'integer' ? 1 : 'any'"
              :data-testid="`cfg-${f.key}-${i}-${sf.key}`"
            />
            <span v-if="sf.p.description || (sf.kind === 'secret' && entrySaved(f.p, e, sf.key))" class="help">{{ [sf.p.description, sf.kind === 'secret' && entrySaved(f.p, e, sf.key) ? t('cf.saved') : ''].filter(Boolean).join(' ') }}</span>
          </label>
        </template>
      </div>
      <button type="button" class="chip add" :data-testid="`cfg-${f.key}-add`" :disabled="f.p.maxItems !== undefined && entries(f.key).length >= f.p.maxItems" @click="addEntry(f.key, f.p)">
        <Icon name="plus" :size="14" />{{ t('cf.add_entry', { name: f.p.items?.title?.trim() || f.label }) }}
      </button>
      <span v-if="errors[f.key]" :id="`cfg-${f.key}-err`" class="help err">{{ errors[f.key] }}</span>
    </fieldset>
    <fieldset v-else-if="f.kind === 'lines'" class="field items" :data-testid="`cfg-${f.key}`" :aria-describedby="describedBy(f.key, f.p, f.kind)">
      <legend class="lbl">{{ f.label }}<span v-if="f.required" aria-hidden="true"> *</span><NewPip id="setting-lists" /></legend>
      <span v-if="help(f.key, f.p, f.kind)" :id="`cfg-${f.key}-help`" class="help">{{ help(f.key, f.p, f.kind) }}</span>
      <div v-for="(_, i) in items(f.key)" :key="i" class="item">
        <input data-1p-ignore
          ref="listEl"
          v-model="(draft[f.key] as string[])[i]"
          class="input"
          :type="f.secret ? 'password' : 'text'"
          :inputmode="numeric(f.p) ? 'decimal' : undefined"
          autocomplete="off"
          spellcheck="false"
          :aria-label="t('cf.item', { name: f.label, n: i + 1 })"
          :data-testid="`cfg-${f.key}-${i}`"
          @paste="pasteItems(f.key, i, $event)"
          @keydown="itemKey(f.key, i, $event, f.p.maxItems)"
        />
        <button type="button" class="chip" :data-testid="`cfg-${f.key}-${i}-remove`" :aria-label="t('cf.remove_entry', { entry: t('cf.item', { name: f.label, n: i + 1 }) })" @click="removeItem(f.key, i)">{{ t('cf.remove') }}</button>
      </div>
      <button type="button" class="chip add" :data-testid="`cfg-${f.key}-add`" :disabled="f.p.maxItems !== undefined && items(f.key).length >= f.p.maxItems" @click="addItem(f.key)">
        <Icon name="plus" :size="14" />{{ t('cf.add') }}
      </button>
      <span v-if="errors[f.key]" :id="`cfg-${f.key}-err`" class="help err">{{ errors[f.key] }}</span>
    </fieldset>
    <label v-else class="field">
      <span class="lbl">{{ f.label }}<span v-if="f.required" aria-hidden="true"> *</span></span>
      <select data-1p-ignore v-if="f.kind === 'choice'" v-model="draft[f.key]" class="input">
        <option v-for="o in f.p.enum" :key="String(o)" :value="o">{{ f.p['x-enum-labels']?.[String(o)] ?? o }}</option>
      </select>
      <textarea data-1p-ignore
        v-else-if="f.kind === 'multiline'"
        v-model="draft[f.key] as string"
        class="input"
        rows="3"
        spellcheck="false"
        autocomplete="off"
        :placeholder="f.secret && secrets?.[f.key] ? '••••••••' : undefined"
        :data-testid="`cfg-${f.key}`"
        :aria-invalid="!!errors[f.key]"
        :aria-describedby="describedBy(f.key, f.p, f.kind)"
      ></textarea>
      <input data-1p-ignore
        v-else
        v-model="draft[f.key]"
        class="input"
        :type="f.kind === 'number' ? 'number' : f.kind === 'secret' ? 'password' : 'text'"
        autocomplete="off"
        :placeholder="f.kind === 'secret' && secrets?.[f.key] ? '••••••••' : undefined"
        :min="f.p.minimum"
        :max="f.p.maximum"
        :step="f.p.type === 'integer' ? 1 : 'any'"
        :data-testid="`cfg-${f.key}`"
        :aria-invalid="!!errors[f.key]"
        :aria-describedby="describedBy(f.key, f.p, f.kind)"
      />
      <span v-if="help(f.key, f.p, f.kind)" :id="`cfg-${f.key}-help`" class="help">{{ help(f.key, f.p, f.kind) }}</span>
      <span v-if="errors[f.key]" :id="`cfg-${f.key}-err`" class="help err">{{ errors[f.key] }}</span>
    </label>
    <div v-if="setup && helpFields.has(f.key)" class="how" :data-testid="`cfg-${f.key}-how`">
      <button type="button" class="adv" :aria-expanded="helpOpen === f.key" :aria-controls="`cfg-${f.key}-how-body`" @click="helpOpen = helpOpen === f.key ? null : f.key">
        <Icon name="chevron" :size="16" class="chev" :class="{ open: helpOpen === f.key }" />{{ t('cf.how_to_get') }}
      </button>
      <SetupGuide v-if="helpOpen === f.key" :id="`cfg-${f.key}-how-body`" :setup="setup" :config="draft" :secrets="secrets" :schema="schema" compact />
    </div>
    <label v-if="choices(f.key, f.p).length" class="field">
      <span class="help">{{ t('cf.choose_for', { field: f.label }) }}</span>
      <select class="input" :data-testid="`cfg-${f.key}-choices`" :disabled="busy" value="" @change="choose(f.key, f.p, $event)">
        <option value="">{{ t('cf.choose_found') }}</option>
        <option v-for="c in choices(f.key, f.p)" :key="c.value" :value="c.value">{{ c.label }} — {{ c.value }}{{ c.description ? ` · ${c.description}` : '' }}</option>
      </select>
      <span v-if="selectedChoice(f.key, f.p)" class="help" :data-testid="`cfg-${f.key}-selected`">{{ selectedChoice(f.key, f.p)?.label }}<template v-if="selectedChoice(f.key, f.p)?.description"> · {{ selectedChoice(f.key, f.p)?.description }}</template></span>
    </label>
    <div v-if="offers(f.key, f.kind, f.p).length" class="found" :data-testid="`cfg-${f.key}-found`">
      <span class="help">{{ t('cf.found') }}<NewPip id="found-addresses" /></span>
      <button v-for="a in offers(f.key, f.kind, f.p)" :key="a" type="button" class="chip" :aria-label="t('cf.use_found', { address: a })" @click="use(f.key, f.kind, a, f.p)">
        <Icon name="plus" :size="14" />{{ a }}
      </button>
    </div>
    </template>
    </template>
    <p v-if="stillNeeded.length" id="cfg-still-needed" class="help" data-testid="cfg-still-needed">{{ t('cf.still_needed', { fields: stillNeeded.join(', ') }) }}</p>
    <button v-if="!bare" v-busy="saving" class="btn btn-primary" type="submit" :disabled="!valid || (busy && !saving)" :aria-describedby="stillNeeded.length ? 'cfg-still-needed' : undefined">{{ t('cf.save') }}</button>
  </form>
</template>

<style scoped>
.cfg {
  display: grid;
  min-width: 0;
  gap: 12px;
  margin-top: 10px;
}
.field {
  display: grid;
  min-width: 0;
  gap: 4px;
}
.lbl {
  font-weight: 700;
  font-size: var(--t-s);
}
.input {
  min-width: 0;
  max-width: 100%;
  width: 100%;
  box-sizing: border-box;
  padding: 8px 10px;
  border-radius: var(--radius-s, 8px);
  border: var(--outline);
  background: var(--surface);
  color: inherit;
  font: inherit;
}
textarea.input {
  resize: vertical;
}
.help {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  min-height: 1em;
}
.found {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  margin-top: -6px;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-height: 32px;
  padding: 4px 10px;
  border-radius: var(--radius-pill);
  border: var(--outline);
  background: var(--surface-2, var(--surface));
  color: inherit;
  font: inherit;
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
  cursor: pointer;
}
.chip:hover {
  border-color: var(--accent);
}
.adv-row {
  display: flex;
  align-items: center;
  gap: 4px;
}
.adv {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-height: 32px;
  padding: 4px 0;
  border: 0;
  background: none;
  color: var(--ink-muted);
  font: inherit;
  font-size: var(--t-s);
  font-weight: 700;
  cursor: pointer;
}
.adv:hover {
  color: inherit;
}
.chev {
  transition: transform 0.15s;
}
.chev.open {
  transform: rotate(90deg);
}
.how {
  display: grid;
  gap: 6px;
  margin-top: -6px;
  min-width: 0;
}
.how .adv {
  justify-self: start;
  font-weight: 600;
}
.help.err {
  color: var(--danger);
}
.entries,
.items {
  gap: 8px;
  margin: 0;
  padding: 0;
  border: 0;
}
.entries legend,
.items legend {
  padding: 0;
  margin-bottom: 4px;
}
.entry {
  display: grid;
  min-width: 0;
  gap: 8px;
  padding: 10px 12px;
  border: var(--outline);
  border-radius: var(--radius-s, 8px);
}
.entry-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.chip.add {
  justify-self: start;
}
.item {
  display: flex;
  min-width: 0;
  align-items: center;
  gap: 8px;
}
.item .input {
  flex: 1;
  min-width: 0;
}
.chip:disabled {
  opacity: 0.5;
  cursor: default;
}
.switch {
  position: relative;
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 40px;
  cursor: pointer;
}
.switch input {
  position: absolute;
  opacity: 0;
  width: 1px;
  height: 1px;
}
.track {
  position: relative;
  flex: none;
  width: 46px;
  height: 28px;
  border-radius: var(--radius-pill);
  background: var(--control-off);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--control-edge);
  transition: background-color 160ms, box-shadow 160ms;
}
.thumb {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 22px;
  height: 22px;
  border-radius: var(--radius-dot);
  background: var(--control-knob);
  transition: transform 180ms var(--ease-spring);
}
.switch input:checked + .track {
  background: var(--switch-on-bg);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--switch-on-edge), var(--control-glow, 0 0 transparent);
}
.switch input:checked + .track .thumb {
  transform: translateX(18px);
  background: var(--switch-on-knob);
  box-shadow: var(--knob-glow, none);
}
.switch input:focus-visible + .track {
  outline: var(--focus-w, 2.5px) var(--focus-style, solid) var(--focus);
  outline-offset: 3px;
}
@media (prefers-reduced-motion: reduce) {
  .track,
  .thumb {
    transition: none;
  }
}
</style>
