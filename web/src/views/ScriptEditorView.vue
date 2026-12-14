<script setup lang="ts">
import IconPicker from '@/components/IconPicker.vue'
// The script editor: the steps as the same cards automations use (or the JSON), its fields and
// how it runs, problems shown as you type, and its recent runs. A script with problems isn't
// saved, so what's saved always runs.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { RouterLink, onBeforeRouteLeave, useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import CodeEditor from '@/components/automations/CodeEditor.vue'
import { useCodeView } from '@/automations/codeView'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import TargetDatalists from '@/components/automations/TargetDatalists.vue'
import ScopeChip from '@/components/settings/ScopeChip.vue'
import SectionEditor from '@/components/automations/SectionEditor.vue'
import TraceView from '@/components/automations/TraceView.vue'
import RunForm from '@/components/scripts/RunForm.vue'
import type { Block, Problem, Trace, TraceSummary } from '@/automations/types'
import { OUTCOME_PILL, outcomeWord, VALID_ID, ago, pretty, slugify } from '@/automations/model'
import type { ScriptDoc, ScriptSummary } from '@/scripts/types'
import { RESERVED_IDS, blankScript, fieldList, otherProblems, scriptPathLabel, steps, toCards } from '@/scripts/model'
import { useScripts } from '@/stores/scripts'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { aroundLink, common, t as tr } from '@/i18n'
import { vRoving } from '@/composables/roving'
import { useBusy, vBusy } from '@/composables/busy'

const route = useRoute()
const router = useRouter()
const store = useScripts()
const hass = useHass()
const toasts = useToasts()

const isNew = computed(() => !route.params.id || route.params.id === 'new')
const id = ref('')
const detail = ref<ScriptSummary | null>(null)
const loadError = ref('')
const doc = ref<ScriptDoc>(blankScript())
const base = ref(pretty(doc.value))
const problems = ref<Problem[]>([])
const scopes = ref<string[]>([])
const checking = ref(false)
const busy = useBusy()
const { view, text, error: textError, show, edit: onText } = useCodeView(doc, (p) => strip(p as unknown as ScriptDoc), (why) => toasts.push(why, 'error'))
const panel = ref<'check' | 'runs'>('check')
const asking = ref(false)

const clone = <T,>(v: T): T => JSON.parse(JSON.stringify(v)) as T
const dirty = computed(() => pretty(doc.value) !== base.value)
const name = (eid: string) => (hass.entities[eid]?.attributes.friendly_name as string | undefined) ?? eid
const errors = computed(() => problems.value.filter((p) => p.severity === 'error'))
const warnings = computed(() => problems.value.filter((p) => p.severity === 'warning'))
const effectiveId = computed(() => (isNew.value ? id.value || slugify(String(doc.value.alias ?? '')).replace(/^automation$/, 'script') : id.value))
const running = computed(() => !!detail.value && store.running(detail.value))

function strip(c: ScriptDoc): ScriptDoc {
  const { id: _id, ...rest } = clone(c)
  void _id
  return rest
}

// ------------------------------------------------------------------ loading

async function load() {
  loadError.value = ''
  traceList.value = []
  openTrace.value = null
  asking.value = false
  if (isNew.value) {
    detail.value = null
    id.value = ''
    doc.value = blankScript()
    base.value = pretty(doc.value)
    return
  }
  const rid = String(route.params.id)
  try {
    detail.value = await store.get(rid)
  } catch (e) {
    loadError.value = e instanceof Error ? e.message : String(e)
    return
  }
  id.value = rid
  doc.value = strip(detail.value.config)
  base.value = pretty(doc.value)
  scopes.value = detail.value.scopes
}

// ------------------------------------------------------------------ checking as you type

let timer: ReturnType<typeof setTimeout> | null = null
let seq = 0
watch(
  doc,
  () => {
    if (timer) clearTimeout(timer)
    timer = setTimeout(check, 450)
  },
  { deep: true, immediate: true },
)
onBeforeUnmount(() => timer && clearTimeout(timer))

async function check() {
  if (!hass.conn) return
  const mine = ++seq
  checking.value = true
  const r = await store.validate({ ...doc.value, id: VALID_ID.test(effectiveId.value) ? effectiveId.value : 'draft' })
  if (mine !== seq) return
  checking.value = false
  problems.value = r.problems
  scopes.value = r.scopes ?? []
}

// ------------------------------------------------------------------ editing

const set = (k: string, v: unknown) => {
  const next = { ...doc.value }
  if (v === undefined || v === '') delete next[k]
  else next[k] = v
  doc.value = next
}
const setSteps = (list: Block[]) => (doc.value = { ...doc.value, sequence: list })

/** A JSON textarea bound to one key (fields, variables): kept as typed until it parses. */
function jsonBox(key: 'fields' | 'variables') {
  const t = ref('')
  const err = ref('')
  watch(
    () => doc.value[key],
    (v) => {
      if (!err.value) t.value = v ? pretty(v) : ''
    },
    { immediate: true },
  )
  function input(v: string) {
    t.value = v
    if (!v.trim()) {
      err.value = ''
      return set(key, undefined)
    }
    try {
      const parsed = JSON.parse(v)
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error()
      err.value = ''
      set(key, parsed)
    } catch {
      err.value = tr('spe.bad_object')
    }
  }
  return { text: t, error: err, input }
}
const fieldsBox = jsonBox('fields')
const variablesBox = jsonBox('variables')

// ------------------------------------------------------------------ saving

const idProblem = computed(() => {
  const sid = effectiveId.value
  if (!VALID_ID.test(sid)) return tr('ed.id_rule')
  if (RESERVED_IDS.includes(sid)) return tr('spe.reserved', { id: sid })
  if (isNew.value && store.list.some((s) => s.id === sid)) return tr('spe.exists', { id: sid })
  return ''
})

async function save() {
  if (textError.value) {
    toasts.push(tr('code.fix_first', { format: view.value === 'yaml' ? 'YAML' : 'JSON' }), 'error')
    return
  }
  const sid = effectiveId.value
  if (idProblem.value) {
    toasts.push(idProblem.value, 'error')
    return
  }
  return busy.run('save', async () => {
    const r = await store.save(sid, { ...doc.value, id: sid })
    if (!r) return
    problems.value = r.problems
    scopes.value = r.scopes
    toasts.push(tr('ed.saved'), 'success')
    base.value = pretty(doc.value)
    if (isNew.value) {
      await router.replace(`/scripts/${sid}`)
      return
    }
    detail.value = await store.get(sid)
  })
}

function remove() {
  const d = detail.value
  if (!d) return
  return busy.run('remove', async () => {
    if (await store.remove(d.id)) {
      base.value = pretty(doc.value)
      void router.push('/scripts')
    }
  })
}

function duplicate() {
  const d = detail.value
  if (!d || busy.is('duplicate') || (dirty.value && !confirm(tr('dup.unsaved')))) return
  return busy.run('duplicate', async () => {
    const nid = await store.duplicate(d.id)
    if (nid) {
      base.value = pretty(doc.value)
      await router.push(`/scripts/${nid}`)
    }
  })
}

function runNow() {
  const d = detail.value
  if (!d) return
  if (fieldList(d.config).length) asking.value = !asking.value
  else return busy.run('run', () => started(store.run(d.id)))
}
function runWith(data: Record<string, unknown>) {
  const d = detail.value
  if (!d) return
  return busy.run('run', async () => {
    if (await started(store.run(d.id, data))) asking.value = false
  })
}
function stop() {
  const d = detail.value
  if (d) return busy.run('stop', () => store.stop(d.id))
}
async function started(p: Promise<boolean>) {
  const ok = await p
  if (ok) setTimeout(() => panel.value === 'runs' && loadTraces(), 700)
  return ok
}

onBeforeRouteLeave(() => (dirty.value ? confirm(tr('ed.leave')) : true))

// ------------------------------------------------------------------ runs

const traceList = ref<TraceSummary[]>([])
const openTrace = ref<Trace | null>(null)
async function loadTraces() {
  if (!detail.value) return
  traceList.value = await store.traces(detail.value.id)
}
function showTrace(runId: string) {
  const d = detail.value
  if (!d) return
  return busy.run(`trace:${runId}`, async () => {
    try {
      openTrace.value = await store.trace(d.id, runId)
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    }
  })
}
watch(panel, (p) => p === 'runs' && loadTraces())

const statusLine = computed(() => {
  const d = detail.value
  if (!d) return tr('ed.not_saved')
  if (running.value) return tr('ls.running')
  return d.last_triggered ? tr('ls.ran', { when: ago(d.last_triggered) }) : tr('ls.not_run')
})

// Last, so everything load() resets already exists.
watch(() => route.params.id, load, { immediate: true })
</script>

<template>
  <div class="editor">
    <datalist id="runewatt-entity-ids">
      <option v-for="e in hass.entityList" :key="e.entity_id" :value="e.entity_id">{{ e.attributes.friendly_name }}</option>
    </datalist>
    <TargetDatalists />

    <RouterLink to="/scripts" class="back"><Icon name="chevron" :size="16" class="flip" />{{ tr('nav.scripts') }}</RouterLink>
    <h1 class="visually-hidden">{{ doc.alias || tr('rt.script') }}</h1>

    <div v-if="loadError" class="unsupported" role="alert">
      <Icon name="alert" :size="26" />
      <div>
        <h2>{{ tr('spe.cant_open') }}</h2>
        <p>{{ loadError }}</p>
      </div>
    </div>

    <template v-else>
      <header class="head">
        <div class="title">
          <label class="visually-hidden" for="alias">{{ tr('nd.name') }}</label>
          <input id="alias" class="alias" :value="doc.alias ?? ''" :placeholder="tr('spe.name_ph')" @input="set('alias', ($event.target as HTMLInputElement).value)" />
          <p class="status">
            <span class="pill" :class="running ? 'pill-accent' : ''">{{ statusLine }}</span>
            <span v-if="detail" class="pill mono">{{ detail.entity_id }}</span>
            <span v-if="dirty" class="pill pill-accent">{{ tr('ed.unsaved') }}</span>
            <span v-if="checking" class="checking">{{ tr('ed.checking') }}</span>
          </p>
        </div>
        <div class="actions">
          <button v-if="detail && running" v-busy="busy.is('stop')" type="button" class="btn btn-small" @click="stop"><Icon name="stop" :size="14" filled />{{ tr('sp.stop') }}</button>
          <button v-else-if="detail" v-busy="busy.is('run') && !asking" type="button" class="btn btn-small" :aria-expanded="fieldList(detail.config).length ? asking : undefined" :title="dirty ? tr('spe.runs_saved') : ''" @click="runNow">
            <Icon name="play" :size="14" filled />{{ tr('sp.run') }}
          </button>
          <button v-if="detail" v-busy="busy.is('duplicate')" type="button" class="btn btn-small btn-ghost" :aria-label="tr('dup.duplicate')" :title="tr('dup.duplicate')" data-testid="script-duplicate" @click="duplicate"><Icon name="copy" :size="16" /></button>
          <button v-if="detail" v-busy="busy.is('remove')" type="button" class="btn btn-small btn-ghost" :aria-label="tr('gen.delete')" data-testid="script-delete" @click="remove"><Icon name="trash" :size="16" /></button>
          <button type="button" class="btn btn-primary" data-testid="script-save" v-busy="busy.is('save')" :disabled="!!textError || errors.length > 0 || (!dirty && !isNew)" :title="errors.length ? tr('au.fix_first') : ''" @click="save">
            <Icon name="check" :size="16" />{{ tr('gen.save') }}
          </button>
        </div>
      </header>

      <div v-if="asking && detail" class="banner">
        <RunForm :doc="detail.config" class="grow" :busy="busy.is('run')" @run="runWith" @cancel="asking = false" />
      </div>

      <div class="layout">
        <div class="main">
          <div class="viewbar">
            <div class="tabs" role="tablist" v-roving :aria-label="tr('ed.view')">
              <button role="tab" type="button" class="tab" :aria-selected="view === 'visual'" @click="show('visual')"><Icon name="list" :size="16" />{{ tr('ed.visual') }}</button>
              <button role="tab" type="button" class="tab" data-testid="script-json" :aria-selected="view === 'text'" @click="show('text')"><Icon name="code" :size="16" />JSON</button>
              <button role="tab" type="button" class="tab" data-testid="script-yaml" :aria-selected="view === 'yaml'" @click="show('yaml') && markSeen('yaml-editor')"><Icon name="code" :size="16" />YAML<NewPip :ids="['yaml-editor']" /></button>
            </div>
          </div>

          <template v-if="view === 'visual'">
            <SectionEditor section="actions" :title="tr('spe.steps')" :empty="tr('spe.steps_empty')" :blocks="steps(doc)" :problems="toCards(problems)" :name="name" @update="setSteps" />

            <details class="more" :open="isNew">
              <summary>{{ tr('spe.more') }}</summary>
              <div class="more-grid">
                <label class="field">
                  <span>{{ tr('ed.id') }}</span>
                  <input class="input mono" :value="isNew ? effectiveId : id" :disabled="!isNew" @input="id = ($event.target as HTMLInputElement).value" />
                  <small v-if="isNew && idProblem" class="bad">{{ idProblem }}</small>
                  <small v-else class="help">{{ isNew ? tr('spe.id_hint') : tr('ed.id_fixed') }}</small>
                </label>
                <label class="field">
                  <span>{{ tr('ce.icon') }}</span>
                  <IconPicker :model-value="doc.icon" @update:model-value="set('icon', $event)" />
                </label>
                <label class="field">
                  <span>{{ tr('spe.mode') }}</span>
                  <select class="input" :value="doc.mode ?? 'single'" @change="set('mode', ($event.target as HTMLSelectElement).value)">
                    <option value="single">{{ tr('spe.single') }}</option>
                    <option value="restart">{{ tr('spe.restart') }}</option>
                    <option value="queued">{{ tr('spe.queued') }}</option>
                    <option value="parallel">{{ tr('spe.parallel') }}</option>
                  </select>
                </label>
                <label v-if="doc.mode === 'queued' || doc.mode === 'parallel'" class="field">
                  <span>{{ tr('ce.at_most') }}</span>
                  <input class="input" type="number" min="1" max="100" :value="doc.max ?? 10" @change="set('max', Number(($event.target as HTMLInputElement).value))" />
                </label>
                <label class="field wide">
                  <span>{{ tr('spe.description') }}</span>
                  <textarea class="input" rows="2" :value="doc.description ?? ''" @input="set('description', ($event.target as HTMLTextAreaElement).value)"></textarea>
                </label>
                <label class="field wide">
                  <span>{{ tr('spe.fields') }}</span>
                  <textarea
                    class="input mono"
                    rows="4"
                    placeholder='{"level": {"description": "Brightness", "required": true, "selector": {"number": {"min": 1, "max": 255}}}}'
                    :value="fieldsBox.text.value"
                    @input="fieldsBox.input(($event.target as HTMLTextAreaElement).value)"
                  ></textarea>
                  <small v-if="fieldsBox.error.value" class="bad">{{ fieldsBox.error.value }}</small>
                  <small v-else class="help">{{ aroundLink(tr('spe.fields_hint'), 'code')[0] }}<code v-pre>{{ level }}</code>{{ aroundLink(tr('spe.fields_hint'), 'code')[1] }}</small>
                </label>
                <label class="field wide">
                  <span>{{ tr('spe.variables') }}</span>
                  <textarea class="input mono" rows="3" placeholder='{"room": "living_room"}' :value="variablesBox.text.value" @input="variablesBox.input(($event.target as HTMLTextAreaElement).value)"></textarea>
                  <small v-if="variablesBox.error.value" class="bad">{{ variablesBox.error.value }}</small>
                  <small v-else class="help">{{ tr('spe.variables_hint') }}</small>
                </label>
              </div>
            </details>
          </template>

          <div v-else class="textview">
            <CodeEditor :model-value="text" :format="view === 'yaml' ? 'yaml' : 'json'" :error="textError" :label="view === 'yaml' ? tr('spe.yaml') : tr('spe.json')" @update:model-value="onText" />
            <ul v-if="problems.length" class="plist">
              <li v-for="p in problems" :key="p.path + p.message" :data-severity="p.severity"><code>{{ p.path || '/' }}</code> {{ p.message }}</li>
            </ul>
          </div>
        </div>

        <aside class="side">
          <div class="tabs small" role="tablist" v-roving :aria-label="tr('spe.panels')">
            <button role="tab" type="button" class="tab" :aria-selected="panel === 'check'" @click="panel = 'check'">
              {{ tr('ed.check') }}<span v-if="errors.length" class="badge">{{ errors.length }}</span>
            </button>
            <button role="tab" type="button" class="tab" :aria-selected="panel === 'runs'" :disabled="!detail" @click="panel = 'runs'">{{ tr('spe.runs') }}</button>
          </div>

          <section v-if="panel === 'check'" class="card">
            <p v-if="!errors.length" class="ok"><Icon name="check" :size="18" />{{ warnings.length ? tr('ed.ok_warnings') : tr('ed.ok') }}</p>
            <p v-else class="bad-line"><Icon name="alert" :size="18" />{{ tr(detail ? 'ed.to_fix_live' : 'ed.to_fix', { count: errors.length }) }}</p>
            <ul v-if="problems.length" class="plist">
              <li v-for="p in problems" :key="p.path + p.message" :data-severity="p.severity">
                <strong>{{ scriptPathLabel(p.path) }}</strong>
                <span>{{ p.message }}</span>
              </li>
            </ul>
            <p v-if="otherProblems(problems).length < problems.length && view === 'visual'" class="help">{{ tr('spe.on_step') }}</p>
            <h3><Icon name="shield" :size="16" />{{ tr('spe.runs_with') }}</h3>
            <p class="help">{{ tr('spe.runs_with_hint') }}</p>
            <div class="chips">
              <ScopeChip v-for="s in scopes" :key="s" :scope="s" />
              <span v-if="!scopes.length" class="help">{{ tr('ed.scopes_later') }}</span>
            </div>
          </section>

          <section v-else class="card">
            <div class="row-head">
              <h3>{{ tr('spe.last_runs') }}</h3>
              <button v-busy="busy.is('traces')" type="button" class="btn btn-small btn-ghost" @click="busy.run('traces', loadTraces)"><Icon name="restart" :size="14" />{{ common('action.refresh') ?? 'Refresh' }}</button>
            </div>
            <ol v-if="traceList.length" class="runs">
              <li v-for="t in traceList" :key="t.run_id">
                <button type="button" class="run" :aria-expanded="openTrace?.run_id === t.run_id" :aria-busy="busy.is(`trace:${t.run_id}`) || undefined" @click="openTrace?.run_id === t.run_id ? (openTrace = null) : showTrace(t.run_id)">
                  <span class="pill" :class="OUTCOME_PILL[t.outcome]">{{ outcomeWord(t.outcome) }}</span>
                  <time class="when" :datetime="t.started">{{ ago(t.started) }}</time>
                  <span class="rdesc">{{ t.message || t.trigger.description }}</span>
                  <span class="busy-spinner" :class="{ on: busy.is(`trace:${t.run_id}`) }" aria-hidden="true"></span>
                </button>
                <TraceView v-if="openTrace?.run_id === t.run_id" :trace="openTrace" class="nested" />
              </li>
            </ol>
            <p v-else class="help">{{ tr('spe.no_runs') }}</p>
          </section>
        </aside>
      </div>
    </template>
  </div>
</template>

<style scoped>
.editor {
  max-width: 1320px;
}
.back {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--ink-muted);
  text-decoration: none;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  margin-bottom: 10px;
}
.back .flip {
  transform: scaleX(-1);
}
.back:hover {
  color: var(--ink);
}
.head {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  justify-content: space-between;
  gap: 16px;
}
.title {
  flex: 1;
  min-width: 260px;
}
.alias {
  width: 100%;
  font-family: var(--font-display);
  font-size: var(--t-3xl);
  font-stretch: 85%;
  font-weight: var(--weight-strong);
  background: none;
  border: 0;
  /* A faint dashed rule says the heading is a field you can type in. */
  border-bottom: 2px dashed color-mix(in oklab, var(--line) 70%, transparent);
  padding: 0;
  outline: none;
  color: var(--ink);
}
.alias:hover {
  border-bottom-color: var(--ink-muted);
}
.alias:focus {
  border-bottom-style: solid;
  border-bottom-color: var(--accent);
}
.status {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 6px;
}
.checking {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.actions {
  display: flex;
  align-items: center;
  gap: 8px;
}
.banner {
  margin-top: 16px;
  padding: 14px 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
  max-width: 560px;
}
.layout {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 400px;
  gap: 28px;
  margin-top: 22px;
  align-items: start;
}
.main {
  display: grid;
  gap: 26px;
}
.side {
  position: sticky;
  top: 18px;
  display: grid;
  gap: 12px;
  max-height: calc(100dvh - 36px);
  overflow: auto;
}
.tabs {
  display: inline-flex;
  gap: 4px;
  padding: 4px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  justify-self: start;
}
.tab {
  min-height: 36px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.tab[aria-selected='true'] {
  background: var(--chosen);
  color: var(--chosen-ink);
}
.tab[disabled] {
  opacity: 0.4;
}
.tabs.small .tab {
  padding: 0 12px;
  font-size: var(--t-s);
}
.badge {
  min-width: 18px;
  height: 18px;
  padding: 0 5px;
  border-radius: var(--radius-pill);
  background: var(--danger);
  color: var(--bg);
  font-size: 11px;
  display: inline-grid;
  place-items: center;
}
.card {
  display: grid;
  gap: 10px;
  padding: 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
}
.card h3 {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-m);
}
.help {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.ok,
.bad-line {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
}
.ok {
  color: var(--on);
}
.bad-line,
.bad {
  color: var(--danger);
  font-size: var(--t-s);
}
.plist {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
  font-size: var(--t-s);
}
.plist li {
  display: grid;
  gap: 2px;
  padding-left: 10px;
  border-left: 3px solid var(--danger);
}
.plist li[data-severity='warning'] {
  border-left-color: var(--warn);
}
.plist code {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.runs {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 4px;
}
.run {
  width: 100%;
  display: grid;
  grid-template-columns: auto auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 8px;
  padding: 8px;
  border-radius: var(--radius-s);
  text-align: left;
  font-size: var(--t-s);
}
.run:hover {
  background: var(--surface-2);
}
.when {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  white-space: nowrap;
}
.rdesc {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.nested {
  padding: 8px 8px 12px 16px;
}
.row-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.more {
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  padding: 4px 16px;
}
.more summary {
  cursor: pointer;
  font-weight: var(--weight-strong);
  padding: 10px 0;
}
.more-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 300px), 1fr));
  gap: 12px 14px;
  padding: 6px 0 16px;
}
.field.wide {
  grid-column: 1 / -1;
}
.mono,
.input.mono {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: var(--t-s);
}
textarea.input.mono {
  min-height: 0;
}
.textview {
  display: grid;
  gap: 10px;
}
.code {
  min-height: 60vh;
  line-height: 1.5;
  tab-size: 2;
}
.unsupported {
  display: flex;
  gap: 16px;
  padding: 22px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  margin-top: 16px;
}
@media (max-width: 1080px) {
  .layout {
    grid-template-columns: minmax(0, 1fr);
  }
  .side {
    position: static;
    max-height: none;
  }
}
</style>
