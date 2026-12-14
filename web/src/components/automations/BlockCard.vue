<script setup lang="ts">
// One trigger, condition or action: a sentence saying what it does, a form for its common
// fields (or its JSON), and the problems the server found in it, right where they are.
import { computed, ref, watch } from 'vue'
import { describedBy, idPart } from '@/composables/describedBy'
import Icon from '@/components/Icon.vue'
import DeviceTriggerPicker from './DeviceTriggerPicker.vue'
import TimeAtPicker from './TimeAtPicker.vue'
import { t } from '@/i18n'
import type { Block, Problem } from '@/automations/types'
import {
  CONDITION_KINDS,
  describe,
  durationText,
  fromList,
  getPath,
  kindOf,
  kindsFor,
  optionLabel,
  parseDuration,
  pathLabel,
  pretty,
  setPath,
  specFor,
  toList,
  type FieldSpec,
  type NameOf,
  type Section,
} from '@/automations/model'

const props = defineProps<{
  section: Section
  block: Block
  index: number
  count: number
  /** Problems at or inside this block (paths relative to the automation). */
  problems: Problem[]
  name: NameOf
  startOpen?: boolean
}>()
const emit = defineEmits<{ update: [Block]; remove: []; move: [number] }>()

const path = computed(() => `/${props.section}/${props.index}`)
const open = ref(props.startOpen || props.problems.some((p) => p.severity === 'error'))
const kind = computed(() => kindOf(props.section, props.block))
// A "continue only if" action is a condition: its form is the condition's.
const spec = computed(() => (props.section === 'actions' && kind.value === 'condition' ? CONDITION_KINDS.find((k) => k.kind === props.block.condition) : specFor(props.section, props.block)))
const actionSpec = computed(() => specFor(props.section, props.block))
const fields = computed(() => spec.value?.fields ?? [])
const asJson = ref(false)
const showJson = computed(() => asJson.value || !fields.value.length || typeof props.block !== 'object')
const sentence = computed(() => describe(props.section, props.block, props.name))
const errors = computed(() => props.problems.filter((p) => p.severity === 'error').length)
const warnings = computed(() => props.problems.length - errors.value)
const uid = `blk-${Math.random().toString(36).slice(2, 9)}`

// --- JSON text for the whole block, and for json fields. Bad JSON isn't sent; it says so.
const text = ref(pretty(props.block))
const textError = ref('')
watch(
  () => props.block,
  (b) => {
    if (!textError.value) text.value = pretty(b)
  },
)
function onText(v: string) {
  text.value = v
  try {
    const parsed = JSON.parse(v)
    textError.value = ''
    emit('update', parsed)
  } catch (e) {
    textError.value = e instanceof Error ? e.message : String(e)
  }
}

const fieldText = ref<Record<string, string>>({})
const fieldError = ref<Record<string, string>>({})
function jsonValue(f: FieldSpec): string {
  if (fieldError.value[f.key]) return fieldText.value[f.key] ?? ''
  const v = getPath(props.block, f.key)
  return v === undefined ? '' : pretty(v)
}
function onJsonField(f: FieldSpec, v: string) {
  fieldText.value[f.key] = v
  if (!v.trim()) {
    fieldError.value[f.key] = ''
    return set(f, undefined)
  }
  try {
    const parsed = JSON.parse(v)
    fieldError.value[f.key] = ''
    set(f, parsed)
  } catch {
    fieldError.value[f.key] = t('bc.field_json')
  }
}

function set(f: FieldSpec, v: unknown) {
  emit('update', setPath(props.block, f.key, v))
}

function value(f: FieldSpec): string {
  const v = getPath(props.block, f.key)
  switch (f.type) {
    case 'entities':
    case 'list':
      return toList(v)
    case 'duration':
      return durationText(v)
    default:
      return v === undefined || v === null ? f.defaultValue ?? '' : String(v)
  }
}

function onInput(f: FieldSpec, raw: string) {
  switch (f.type) {
    case 'entities':
    case 'list':
      return set(f, fromList(raw))
    case 'number':
      return set(f, raw === '' ? undefined : Number(raw))
    case 'select':
      return set(f, raw === '' ? undefined : f.numeric ? Number(raw) : raw)
    case 'duration':
      return set(f, parseDuration(raw))
    default:
      return set(f, raw === '' ? undefined : raw)
  }
}

function changeKind(k: string) {
  const s = kindsFor(props.section).find((x) => x.kind === k)
  if (s) emit('update', s.blank())
}

const problemsHere = (f: FieldSpec) => props.problems.filter((p) => p.path === `${path.value}/${f.key.replace(/\./g, '/')}`)
// Each field is named by its label alone (not the messages inside the label with it), and described by its help or
// error and its problems, so a screen reader reads them when the field takes focus.
const msgId = (f: FieldSpec, part: string) => `${uid}-${idPart(f.key)}-${part}`
const fieldHelp = (f: FieldSpec) =>
  describedBy(fieldError.value[f.key] ? msgId(f, 'err') : f.help && msgId(f, 'help'), ...problemsHere(f).map((_, i) => msgId(f, `p${i}`)))
const shownFieldKeys = computed(() => new Set(fields.value.map((f) => `${path.value}/${f.key.replace(/\./g, '/')}`)))
// A time trigger's times have a form of their own, which shows no problems itself.
const timeAt = computed(() => props.section === 'triggers' && kind.value === 'time')
const otherProblems = computed(() => (showJson.value || timeAt.value ? props.problems : props.problems.filter((p) => !shownFieldKeys.value.has(p.path))))
</script>

<template>
  <li class="block" :class="{ open, bad: errors > 0 }" :data-section="section">
    <div class="bar">
      <button type="button" class="summary" :aria-expanded="open" :aria-controls="uid" @click="open = !open">
        <span class="kind-icon"><Icon :name="actionSpec?.icon ?? 'dot'" :size="18" /></span>
        <span class="sentence">{{ sentence }}</span>
        <span v-if="errors" class="pill pill-danger">{{ t('bc.problems', { count: errors }) }}</span>
        <span v-else-if="warnings" class="pill pill-warn">{{ t('bc.warnings', { count: warnings }) }}</span>
        <Icon name="chevron" :size="16" class="chev" />
      </button>
      <div class="tools">
        <button type="button" class="icon-btn" :disabled="index === 0" :aria-label="t('bc.up', { what: sentence })" @click="emit('move', -1)"><Icon name="up" :size="16" /></button>
        <button type="button" class="icon-btn" :disabled="index === count - 1" :aria-label="t('bc.down', { what: sentence })" @click="emit('move', 1)"><Icon name="down" :size="16" /></button>
        <button type="button" class="icon-btn" :aria-label="t('bc.remove', { what: sentence })" @click="emit('remove')"><Icon name="trash" :size="16" /></button>
      </div>
    </div>

    <div v-if="open" :id="uid" class="body">
      <div class="body-head">
        <label class="field kind">
          <span>{{ t('bc.kind') }}</span>
          <select class="input" :value="kind" @change="changeKind(($event.target as HTMLSelectElement).value)">
            <option v-if="!actionSpec" :value="kind">{{ kind || t('bc.unknown') }}</option>
            <option v-for="k in kindsFor(section)" :key="k.kind" :value="k.kind">{{ t(k.label) }}</option>
          </select>
        </label>
        <button v-if="fields.length && typeof block === 'object'" type="button" class="btn btn-small btn-ghost" :aria-pressed="asJson" @click="asJson = !asJson">
          <Icon name="code" :size="15" />{{ asJson ? t('bc.form') : 'JSON' }}
        </button>
      </div>

      <label v-if="showJson" class="field">
        <span>JSON</span>
        <textarea class="input mono" :value="text" spellcheck="false" rows="8" :aria-invalid="!!textError" :aria-describedby="textError ? `${uid}-json` : undefined" @input="onText(($event.target as HTMLTextAreaElement).value)"></textarea>
        <small v-if="textError" :id="`${uid}-json`" class="bad-json">{{ t('ed.bad_json', { error: textError }) }}</small>
      </label>

      <DeviceTriggerPicker v-else-if="kind === 'device_event'" :block="block" :name="name" @update="emit('update', $event)" />
      <TimeAtPicker v-else-if="timeAt" :block="block" :name="name" @update="emit('update', $event)" />
      <div v-else class="fields">
        <template v-for="f in fields" :key="f.key">
          <label v-if="f.type === 'bool'" class="check">
            <input type="checkbox" :checked="getPath(block, f.key) !== false && getPath(block, f.key) !== undefined" @change="set(f, ($event.target as HTMLInputElement).checked)" />
            <span>{{ t(f.label) }}</span>
          </label>
          <label v-else class="field" :class="{ wide: f.type === 'template' || f.type === 'json' }">
            <span>{{ t(f.label) }}</span>
            <select v-if="f.type === 'select'" class="input" :aria-label="t(f.label)" :aria-describedby="fieldHelp(f)" :value="value(f)" @change="onInput(f, ($event.target as HTMLSelectElement).value)">
              <option v-for="o in f.options" :key="o" :value="o">{{ o ? optionLabel(o) : t('bc.any') }}</option>
            </select>
            <textarea
              v-else-if="f.type === 'template'"
              class="input mono"
              rows="2"
              spellcheck="false"
              :value="value(f)"
              :aria-invalid="problemsHere(f).some((p) => p.severity === 'error')"
              :aria-label="t(f.label)" :aria-describedby="fieldHelp(f)"
              @input="onInput(f, ($event.target as HTMLTextAreaElement).value)"
            ></textarea>
            <textarea v-else-if="f.type === 'json'" class="input mono" rows="3" spellcheck="false" :value="jsonValue(f)" placeholder="{}" :aria-invalid="!!fieldError[f.key]" :aria-label="t(f.label)" :aria-describedby="fieldHelp(f)" @input="onJsonField(f, ($event.target as HTMLTextAreaElement).value)"></textarea>
            <input
              v-else
              class="input"
              :type="f.type === 'number' ? 'number' : 'text'"
              step="any"
              :list="f.type === 'entities' ? 'runewatt-entity-ids' : f.datalist"
              :placeholder="f.placeholderKey ? t(f.placeholderKey) : f.placeholder"
              :value="value(f)"
              :aria-invalid="problemsHere(f).some((p) => p.severity === 'error')"
              :aria-label="t(f.label)" :aria-describedby="fieldHelp(f)"
              @change="onInput(f, ($event.target as HTMLInputElement).value)"
            />
            <small v-if="fieldError[f.key]" :id="msgId(f, 'err')" class="bad-json">{{ fieldError[f.key] }}</small>
            <small v-else-if="f.help" :id="msgId(f, 'help')" class="help">{{ t(f.help) }}</small>
            <small v-for="(p, i) in problemsHere(f)" :id="msgId(f, `p${i}`)" :key="p.message" class="problem" :data-severity="p.severity" role="alert"><Icon name="alert" :size="14" />{{ p.message }}</small>
          </label>
        </template>
      </div>

      <ul v-if="otherProblems.length" class="problems">
        <li v-for="p in otherProblems" :key="p.path + p.message" class="problem" :data-severity="p.severity" role="alert">
          <Icon name="alert" :size="14" />
          <span><strong v-if="p.path !== path">{{ pathLabel(p.path) }}: </strong>{{ p.message }}</span>
        </li>
      </ul>
    </div>
    <ul v-else-if="problems.length" class="problems closed">
      <li v-for="p in problems.slice(0, 2)" :key="p.path + p.message" class="problem" :data-severity="p.severity"><Icon name="alert" :size="14" />{{ p.message }}</li>
    </ul>
  </li>
</template>

<style scoped>
.block {
  list-style: none;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
  transition: border-color 160ms;
}
.block.bad {
  box-shadow: inset 4px 0 0 var(--danger);
}
.block.open {
  border-color: color-mix(in oklab, var(--accent) 45%, var(--line));
}
.bar {
  display: flex;
  align-items: center;
  gap: 4px;
  padding-right: 8px;
}
.summary {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 12px 14px;
  text-align: left;
  font-weight: var(--weight-strong);
}
.kind-icon {
  display: grid;
  place-items: center;
  width: 32px;
  height: 32px;
  flex: none;
  border-radius: 10px;
  background: var(--surface-2);
  color: var(--accent);
}
.block[data-section='triggers'] .kind-icon {
  color: var(--glow);
}
.block[data-section='conditions'] .kind-icon {
  color: var(--state-motion);
}
.sentence {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.chev {
  flex: none;
  color: var(--ink-muted);
  transition: transform 200ms;
}
.open .chev {
  transform: rotate(90deg);
}
.tools {
  display: flex;
  gap: 2px;
  opacity: 0.55;
  transition: opacity 160ms;
}
.block:hover .tools,
.block:focus-within .tools {
  opacity: 1;
}
.icon-btn {
  width: 32px;
  height: 32px;
  display: grid;
  place-items: center;
  border-radius: 8px;
  color: var(--ink-muted);
}
.icon-btn:hover:not([disabled]) {
  background: var(--surface-2);
  color: var(--ink);
}
.icon-btn[disabled] {
  opacity: 0.35;
}
.body {
  padding: 4px 16px 16px 58px;
  display: grid;
  gap: 14px;
}
.body-head {
  display: flex;
  align-items: end;
  gap: 10px;
}
.kind {
  flex: 1;
  max-width: 320px;
}
.fields {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
  align-items: start;
  gap: 12px 14px;
}
.field.wide {
  grid-column: 1 / -1;
}
.input.mono,
textarea.mono {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: var(--t-s);
  min-height: 0;
  padding: 10px 12px;
}
.input[aria-invalid='true'] {
  border-color: var(--danger);
}
.check {
  display: flex;
  align-items: center;
  gap: 10px;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  align-self: end;
  min-height: 46px;
}
.check input {
  width: 20px;
  height: 20px;
  accent-color: var(--accent);
}
.help {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.bad-json {
  color: var(--warn);
  font-size: var(--t-xs);
}
.problems {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 6px;
}
.problems.closed {
  padding: 0 16px 12px 58px;
}
.problem {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  font-size: var(--t-s);
  color: var(--danger);
}
.problem[data-severity='warning'] {
  color: var(--warn);
}
.problem :deep(svg) {
  flex: none;
  margin-top: 3px;
}
@media (max-width: 640px) {
  .body {
    padding-left: 16px;
  }
  /* Phones: the sentence gets the full width; move and remove show once the block is open. */
  .block:not(.open) .tools {
    display: none;
  }
  .tools {
    opacity: 1;
  }
  /* Open, the sentence keeps the whole first row and the tools get a row of their own, so the
     sentence never squeezes down to a letter per line beside them. */
  .block.open .bar {
    flex-wrap: wrap;
    row-gap: 0;
  }
  .block.open .summary {
    flex: 1 1 100%;
  }
  .block.open .tools {
    margin-left: auto;
  }
  .icon-btn {
    width: 40px;
    height: 40px;
  }
}
</style>
