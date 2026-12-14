<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { locale, t } from '@/i18n'
import type { ConfigChoice, JsonSchema, PluginSetup } from '@/plugins/types'
import Icon from '../Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { humanize, isAdvanced, orderedKeys } from './configFields'
import SetupGuide from './SetupGuide.vue'
import { vBusy } from '@/composables/busy'

// A form generated from a plugin's config JSON Schema (flat: docs/plugins.md): text, numbers,
// switches and choices; lists one per line; `multiline` text; and passwords, which are never
// sent back (the server only says whether each is set, and an empty box keeps it). So are the
// other fields the server treats as secrets (`secrets` names them all), lists of keys among
// them. The server validates again before restarting the plugin, so this is a convenience, not
// the check. `found` are addresses Runewatt heard this plugin's devices at: offered under an
// address field (`host`, `*_host`, `hosts`, `*_hosts`) until one is in it. Fields come in the
// plugin's order, tuning ones (poll intervals, timeouts, `x-advanced`) last under a collapsed
// "Advanced" toggle (configFields.ts). The settings a plugin's `setup.help_fields` names get a
// "How to get this" disclosure with its setup steps and links (SetupGuide.vue).
const props = defineProps<{ schema: JsonSchema; value: Record<string, unknown>; secrets?: Record<string, boolean>; found?: string[]; choices?: Record<string, ConfigChoice[]>; busy?: boolean; saving?: boolean; setup?: PluginSetup
  /** Leave out the form's own Save: the sheet around it saves the form with everything else. */
  bare?: boolean }>()
// `draft` reports the form as typed, so setup links can use an address before it is saved.
const emit = defineEmits<{ save: [config: Record<string, unknown>]; draft: [config: Record<string, unknown>] }>()

type Kind = 'choice' | 'switch' | 'number' | 'text' | 'multiline' | 'secret' | 'lines'

function kindOf(key: string, p: JsonSchema): Kind {
  if (p.enum) return 'choice'
  if (p.type === 'boolean') return 'switch'
  if (p.type === 'number' || p.type === 'integer') return 'number'
  if (p.type === 'array') return 'lines'
  if (p.format === 'password' || isSecret(key, p)) return 'secret'
  if (p.format === 'multiline') return 'multiline'
  return 'text'
}

/** Never sent back by the server: a password, a list of them, or a field it names in `secrets`. */
function isSecret(key: string, p: JsonSchema): boolean {
  return p.format === 'password' || p.items?.format === 'password' || (!!props.secrets && key in props.secrets)
}

function numeric(p: JsonSchema): boolean {
  return p.items?.type === 'number' || p.items?.type === 'integer'
}

function lines(v: unknown): string[] {
  return String(v ?? '')
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
}

function shown(key: string, p: JsonSchema, v: unknown): unknown {
  const k = kindOf(key, p)
  const value = v ?? p.default
  if (k === 'secret') return ''
  if (k === 'lines') return Array.isArray(value) ? value.join('\n') : ''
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
    return { key, p, label: label(key, p), kind: kindOf(key, p), secret: isSecret(key, p), required, advanced: isAdvanced(key, p, required) }
  })
  // A form of only tuning settings has nothing to tuck them under.
  if (all.every((f) => f.advanced)) for (const f of all) f.advanced = false
  return [...all.filter((f) => !f.advanced), ...all.filter((f) => f.advanced)]
})
const firstAdvanced = computed(() => fields.value.find((f) => f.advanced)?.key)

const UNIT_TEXT = { seconds: 'cf.unit_seconds', minutes: 'cf.unit_minutes', milliseconds: 'cf.unit_milliseconds', hours: 'cf.unit_hours' } as const

function label(key: string, p: JsonSchema): string {
  return p.title?.trim() || humanize(key, (unit) => (unit in UNIT_TEXT ? t(UNIT_TEXT[unit as keyof typeof UNIT_TEXT]) : unit))
}

function problem(key: string, p: JsonSchema, kind: Kind, required: boolean): string | null {
  const v = draft.value[key]
  if (v === '' || v === undefined || v === null) return required && !(isSecret(key, p) && props.secrets?.[key]) ? t('cf.required') : null
  if (kind === 'number') {
    const n = Number(v)
    if (Number.isNaN(n)) return t('cf.nan')
    if (p.type === 'integer' && !Number.isInteger(n)) return t('cf.whole')
    if (p.minimum !== undefined && n < p.minimum) return t('cf.min', { n: p.minimum.toLocaleString(locale.value) })
    if (p.maximum !== undefined && n > p.maximum) return t('cf.max', { n: p.maximum.toLocaleString(locale.value) })
  }
  if (kind === 'lines' && numeric(p)) {
    const whole = p.items?.type === 'integer'
    const bad = lines(v).findIndex((l) => Number.isNaN(Number(l)) || (whole && !Number.isInteger(Number(l))))
    if (bad >= 0) return t(whole ? 'cf.line_whole' : 'cf.line_num', { line: bad + 1 })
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

/** Found addresses not yet in an address field. */
function offers(key: string, kind: Kind): string[] {
  const list = kind === 'text' ? /(^|_)host$/.test(key) : kind === 'lines' && /(^|_)hosts$/.test(key)
  if (!list || !props.found?.length) return []
  const have = new Set(lines(draft.value[key]))
  return props.found.filter((a) => !have.has(a))
}
function use(key: string, kind: Kind, address: string) {
  draft.value[key] = kind === 'lines' ? [...lines(draft.value[key]), address].join('\n') : address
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
  const saved = isSecret(key, p) && props.secrets?.[key]
  if (kind === 'lines') {
    const each = d ? `${d} ${t('cf.one_per')}` : t('cf.one_per')
    return saved ? `${each} ${t('cf.saved_list')}` : each
  }
  if (saved) return d ? `${d} ${t('cf.saved')}` : t('cf.saved')
  return d
}

/** The settings to send, as `save` would. */
function collect(): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const { key, p, kind, secret } of fields.value) {
    const v = draft.value[key]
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
    <template v-if="!f.advanced || showAdvanced">
    <div v-if="f.kind === 'switch'" class="field">
      <label class="switch">
        <input data-1p-ignore v-model="draft[f.key]" type="checkbox" role="switch" :data-testid="`cfg-${f.key}`" :aria-describedby="describedBy(f.key, f.p, f.kind)" />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        <span class="lbl">{{ f.label }}</span>
      </label>
      <span v-if="help(f.key, f.p, f.kind)" :id="`cfg-${f.key}-help`" class="help">{{ help(f.key, f.p, f.kind) }}</span>
      <span v-if="errors[f.key]" :id="`cfg-${f.key}-err`" class="help err">{{ errors[f.key] }}</span>
    </div>
    <label v-else class="field">
      <span class="lbl">{{ f.label }}<span v-if="f.required" aria-hidden="true"> *</span></span>
      <select data-1p-ignore v-if="f.kind === 'choice'" v-model="draft[f.key]" class="input">
        <option v-for="o in f.p.enum" :key="String(o)" :value="o">{{ f.p['x-enum-labels']?.[String(o)] ?? o }}</option>
      </select>
      <textarea data-1p-ignore
        v-else-if="f.kind === 'lines' || f.kind === 'multiline'"
        v-model="draft[f.key] as string"
        class="input"
        :rows="f.kind === 'lines' ? 4 : 3"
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
    <div v-if="offers(f.key, f.kind).length" class="found" :data-testid="`cfg-${f.key}-found`">
      <span class="help">{{ t('cf.found') }}<NewPip id="found-addresses" /></span>
      <button v-for="a in offers(f.key, f.kind)" :key="a" type="button" class="chip" :aria-label="t('cf.use_found', { address: a })" @click="use(f.key, f.kind, a)">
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
