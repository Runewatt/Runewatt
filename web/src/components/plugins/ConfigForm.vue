<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { JsonSchema } from '@/plugins/types'

// A form generated from a plugin's config JSON Schema (flat objects of string / number /
// integer / boolean / enum properties). The server validates again before restarting the
// plugin, so this is a convenience, not the check.
const props = defineProps<{ schema: JsonSchema; value: Record<string, unknown> }>()
const emit = defineEmits<{ save: [config: Record<string, unknown>] }>()

const draft = ref<Record<string, unknown>>({})
watch(
  () => props.value,
  (v) => {
    const out: Record<string, unknown> = {}
    for (const [k, p] of Object.entries(props.schema.properties ?? {})) out[k] = v[k] ?? p.default ?? (p.type === 'boolean' ? false : '')
    draft.value = out
  },
  { immediate: true, deep: true },
)

const fields = computed(() => Object.entries(props.schema.properties ?? {}).map(([key, p]) => ({ key, p, required: props.schema.required?.includes(key) ?? false })))

function problem(key: string, p: JsonSchema, required: boolean): string | null {
  const v = draft.value[key]
  if (v === '' || v === undefined || v === null) return required ? 'Required' : null
  if (p.type === 'number' || p.type === 'integer') {
    const n = Number(v)
    if (Number.isNaN(n)) return 'Must be a number'
    if (p.type === 'integer' && !Number.isInteger(n)) return 'Must be a whole number'
    if (p.minimum !== undefined && n < p.minimum) return `At least ${p.minimum}`
    if (p.maximum !== undefined && n > p.maximum) return `At most ${p.maximum}`
  }
  return null
}
const problems = computed(() => Object.fromEntries(fields.value.map((f) => [f.key, problem(f.key, f.p, f.required)])))
const valid = computed(() => Object.values(problems.value).every((x) => !x))

function save() {
  const out: Record<string, unknown> = {}
  for (const { key, p } of fields.value) {
    const v = draft.value[key]
    if (v === '' || v === undefined) continue
    out[key] = p.type === 'number' || p.type === 'integer' ? Number(v) : v
  }
  emit('save', out)
}
</script>

<template>
  <form class="cfg" @submit.prevent="save">
    <label v-for="f in fields" :key="f.key" class="field">
      <span class="lbl">{{ f.p.title ?? f.key }}<span v-if="f.required" aria-hidden="true"> *</span></span>
      <select v-if="f.p.enum" v-model="draft[f.key]" class="input">
        <option v-for="o in f.p.enum" :key="String(o)" :value="o">{{ f.p['x-enum-labels']?.[String(o)] ?? o }}</option>
      </select>
      <input v-else-if="f.p.type === 'boolean'" v-model="draft[f.key]" type="checkbox" class="check" />
      <input
        v-else
        v-model="draft[f.key]"
        class="input"
        :type="f.p.type === 'number' || f.p.type === 'integer' ? 'number' : 'text'"
        :min="f.p.minimum"
        :max="f.p.maximum"
        :step="f.p.type === 'integer' ? 1 : 'any'"
        :aria-invalid="!!problems[f.key]"
        :aria-describedby="`cfg-${f.key}-help`"
      />
      <span :id="`cfg-${f.key}-help`" class="help" :class="{ err: problems[f.key] }">{{ problems[f.key] ?? f.p.description ?? '' }}</span>
    </label>
    <button class="btn btn-primary" type="submit" :disabled="!valid">Save and restart plugin</button>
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
.help {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  min-height: 1em;
}
.help.err {
  color: var(--danger);
}
</style>
