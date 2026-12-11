<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { locale, t } from '@/i18n'
import type { JsonSchema } from '@/plugins/types'
import Icon from '../Icon.vue'
import NewPip from '@/components/NewPip.vue'

// A form generated from a plugin's config JSON Schema (flat: docs/plugins.md): text, numbers,
// switches and choices; lists one per line; `multiline` text; and passwords, which are never
// sent back (the server only says whether each is set, and an empty box keeps it). So are the
// other fields the server treats as secrets (`secrets` names them all), lists of keys among
// them. The server validates again before restarting the plugin, so this is a convenience, not
// the check. `found` are addresses Runewatt heard this plugin's devices at: offered under an
// address field (`host`, `*_host`, `hosts`, `*_hosts`) until one is in it.
const props = defineProps<{ schema: JsonSchema; value: Record<string, unknown>; secrets?: Record<string, boolean>; found?: string[]; busy?: boolean }>()
const emit = defineEmits<{ save: [config: Record<string, unknown>] }>()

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
watch(
  () => props.value,
  (v) => {
    const out: Record<string, unknown> = {}
    for (const [k, p] of Object.entries(props.schema.properties ?? {})) out[k] = shown(k, p, v[k])
    draft.value = out
  },
  { immediate: true, deep: true },
)

const fields = computed(() =>
  Object.entries(props.schema.properties ?? {}).map(([key, p]) => ({
    key,
    p,
    kind: kindOf(key, p),
    secret: isSecret(key, p),
    required: props.schema.required?.includes(key) ?? false,
  })),
)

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

function save() {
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
  emit('save', out)
}
</script>

<template>
  <form class="cfg" @submit.prevent="save">
    <template v-for="f in fields" :key="f.key">
    <label class="field">
      <span class="lbl">{{ f.p.title ?? f.key }}<span v-if="f.required" aria-hidden="true"> *</span></span>
      <select data-1p-ignore v-if="f.kind === 'choice'" v-model="draft[f.key]" class="input">
        <option v-for="o in f.p.enum" :key="String(o)" :value="o">{{ f.p['x-enum-labels']?.[String(o)] ?? o }}</option>
      </select>
      <input data-1p-ignore v-else-if="f.kind === 'switch'" v-model="draft[f.key]" type="checkbox" class="check" />
      <textarea data-1p-ignore
        v-else-if="f.kind === 'lines' || f.kind === 'multiline'"
        v-model="draft[f.key] as string"
        class="input"
        :rows="f.kind === 'lines' ? 4 : 3"
        spellcheck="false"
        autocomplete="off"
        :placeholder="f.secret && secrets?.[f.key] ? '••••••••' : undefined"
        :data-testid="`cfg-${f.key}`"
        :aria-invalid="!!problems[f.key]"
        :aria-describedby="`cfg-${f.key}-help`"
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
        :aria-invalid="!!problems[f.key]"
        :aria-describedby="`cfg-${f.key}-help`"
      />
      <span :id="`cfg-${f.key}-help`" class="help" :class="{ err: problems[f.key] }">{{ problems[f.key] ?? help(f.key, f.p, f.kind) }}</span>
    </label>
    <div v-if="offers(f.key, f.kind).length" class="found" :data-testid="`cfg-${f.key}-found`">
      <span class="help">{{ t('cf.found') }}<NewPip id="found-addresses" /></span>
      <button v-for="a in offers(f.key, f.kind)" :key="a" type="button" class="chip" :aria-label="t('cf.use_found', { address: a })" @click="use(f.key, f.kind, a)">
        <Icon name="plus" :size="14" />{{ a }}
      </button>
    </div>
    </template>
    <button class="btn btn-primary" type="submit" :disabled="!valid || busy">{{ t('cf.save') }}</button>
  </form>
</template>

<style scoped>
.cfg {
  display: grid;
  gap: 12px;
  margin-top: 10px;
}
.field {
  display: grid;
  gap: 4px;
}
.lbl {
  font-weight: 700;
  font-size: var(--t-s);
}
.input {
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
  border-radius: 999px;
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
.help.err {
  color: var(--danger);
}
</style>
