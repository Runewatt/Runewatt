<script setup lang="ts">
import InfiniteScroll from '@/components/InfiniteScroll.vue'
// The automation editor: When / And if / Then as plain-sentence cards with forms (or the JSON),
// problems shown where they are as you type, and panels to check, test (dry run and replay),
// see runs and go back to earlier versions. Saving never loses work: a version with problems
// is kept as the pending version while the live one keeps running.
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
import ReviewSheet from '@/components/automations/ReviewSheet.vue'
import type { AutomationDetail, AutomationDoc, Block, DryRunResult, Problem, ReplayResult, Trace, TraceSummary, Version } from '@/automations/types'
import { TRACE_PAGE } from '@/automations/types'
import {
  OUTCOME_PILL,
  outcomeWord,
  VALID_ID,
  ago,
  blankAutomation,
  blocks,
  describeTrigger,
  generalProblems,
  lineDiff,
  missingItems,
  missingText,
  pathLabel,
  pretty,
  slugify,
  withBlocks,
  type Section,
} from '@/automations/model'
import { automationIdeas } from '@/automations/ideas'
import { useAutomations } from '@/stores/automations'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { aroundLink, common, locale, slotted, t as tr } from '@/i18n'
import { stateWord } from '@/utils/entity'
import { vRoving } from '@/composables/roving'
import { useBusy, vBusy } from '@/composables/busy'

const route = useRoute()
const router = useRouter()
const store = useAutomations()
const hass = useHass()
const toasts = useToasts()

const isNew = computed(() => !route.params.id || route.params.id === 'new')
const id = ref('')
const idTouched = ref(false)
const detail = ref<AutomationDetail | null>(null)
const loadError = ref('')
const doc = ref<AutomationDoc>(blankAutomation())
const base = ref(pretty(doc.value))
const editingPending = ref(false)
const problems = ref<Problem[]>([])
const scopes = ref<string[]>([])
const missing = ref<string[]>([])
const checking = ref(false)
const busy = useBusy()
/** The switch's new position while the server takes it. */
const flipping = ref<boolean | null>(null)
const { view, text, error: textError, show, edit: onText } = useCodeView(doc, (p) => strip(p as unknown as AutomationDoc), (why) => toasts.push(why, 'error'))
const panel = ref<'check' | 'test' | 'runs' | 'versions'>('check')
const reviewing = ref<string | null>(null)

const clone = <T,>(v: T): T => JSON.parse(JSON.stringify(v)) as T
const dirty = computed(() => pretty(doc.value) !== base.value)
const name = (eid: string) => (hass.entities[eid]?.attributes.friendly_name as string | undefined) ?? eid
const errors = computed(() => problems.value.filter((p) => p.severity === 'error'))
const warnings = computed(() => problems.value.filter((p) => p.severity === 'warning'))
const effectiveId = computed(() => (isNew.value ? id.value || slugify(String(doc.value.alias ?? '')) : id.value))

// ------------------------------------------------------------------ loading

/** The suggestion `?idea=` names (see the Automations page), made fresh from the house's entities. */
function fromIdea(): AutomationDoc | null {
  const key = route.query.idea
  if (typeof key !== 'string') return null
  const { groups, ungrouped } = hass.areaGroups
  const idea = automationIdeas({ areas: hass.areas, groups, ungrouped }).find((i) => i.key === key)
  return idea ? clone(idea.doc) : null
}

async function load() {
  loadError.value = ''
  results.value = { dry: null, replay: null }
  traceList.value = []
  openTrace.value = null
  versionList.value = []
  if (isNew.value) {
    detail.value = null
    id.value = ''
    idTouched.value = false
    editingPending.value = false
    doc.value = fromIdea() ?? blankAutomation()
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
  const d = detail.value
  if (d.pending?.visible && d.pending.config) {
    editPending()
  } else {
    editLive()
  }
  if (route.query.review === '1' && (d.proposed || d.pending)) reviewing.value = rid
}

function strip(c: AutomationDoc): AutomationDoc {
  const { id: _id, ...rest } = clone(c)
  return rest
}

function editPending() {
  const p = detail.value?.pending
  if (!p?.config) return
  doc.value = strip(p.config)
  base.value = pretty(doc.value)
  problems.value = p.problems ?? []
  editingPending.value = true
}

function editLive() {
  const c = detail.value?.config
  doc.value = c ? strip(c) : blankAutomation()
  base.value = pretty(doc.value)
  editingPending.value = false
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
  if (mine !== seq || !r) return
  checking.value = false
  problems.value = r.problems
  scopes.value = r.scopes ?? []
  missing.value = r.missing_scopes ?? []
}

// ------------------------------------------------------------------ editing

const sections: Section[] = ['triggers', 'conditions', 'actions']
const setBlocks = (s: Section, list: Block[]) => (doc.value = withBlocks(doc.value, s, list))
const set = (k: string, v: unknown) => {
  const next = { ...doc.value }
  if (v === undefined || v === '') delete next[k]
  else next[k] = v
  doc.value = next
}

const variablesText = ref('')
const variablesError = ref('')
watch(
  () => doc.value.variables,
  (v) => {
    if (!variablesError.value) variablesText.value = v ? pretty(v) : ''
  },
  { immediate: true },
)
function onVariables(v: string) {
  variablesText.value = v
  if (!v.trim()) {
    variablesError.value = ''
    return set('variables', undefined)
  }
  try {
    variablesError.value = ''
    set('variables', JSON.parse(v))
  } catch {
    variablesError.value = tr('aue.bad_json')
  }
}

// ------------------------------------------------------------------ saving

async function save() {
  if (textError.value) {
    toasts.push(tr('code.fix_first', { format: view.value === 'yaml' ? 'YAML' : 'JSON' }), 'error')
    return
  }
  const sid = effectiveId.value
  if (!VALID_ID.test(sid)) {
    toasts.push(tr('ed.id_rule'), 'error')
    return
  }
  if (isNew.value && store.list.some((a) => a.id === sid)) {
    toasts.push(tr('aue.exists', { id: sid }), 'error')
    return
  }
  return busy.run('save', async () => {
    const r = await store.save({ ...doc.value, id: sid })
    if (!r) return
    problems.value = r.problems
    if (r.live) scopes.value = r.scopes
    toasts.push(r.message, r.live ? 'success' : 'info')
    base.value = pretty(doc.value)
    if (isNew.value) {
      await router.replace(`/automations/${sid}`)
      return
    }
    detail.value = await store.get(sid)
    editingPending.value = !r.live
  })
}

function discardPending() {
  const d = detail.value
  if (!d || busy.is('discard') || !confirm(tr('aue.discard_confirm'))) return
  return busy.run('discard', async () => {
    const r = await store.discardPending(d.id)
    if (!r) return
    if (r.deleted) {
      base.value = pretty(doc.value)
      return void router.push('/automations')
    }
    detail.value = await store.get(d.id)
    editLive()
  })
}

function remove() {
  const d = detail.value
  if (!d) return
  return busy.run('remove', async () => {
    if (await store.remove(d.id)) {
      base.value = pretty(doc.value)
      void router.push('/automations')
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
      await router.push(`/automations/${nid}`)
    }
  })
}

function toggle() {
  const d = detail.value
  if (!d) return
  return busy.run('toggle', async () => {
    flipping.value = !d.enabled
    try {
      if (await store.setEnabled(d.id, !d.enabled)) detail.value = await store.get(d.id)
    } finally {
      flipping.value = null
    }
  })
}

function runNow() {
  const d = detail.value
  if (!d) return
  return busy.run('run', async () => {
    const r = await store.trigger(d.id)
    if (r) setTimeout(() => panel.value === 'runs' && loadTraces(), 600)
  })
}

onBeforeRouteLeave(() => (dirty.value ? confirm(tr('ed.leave')) : true))

// ------------------------------------------------------------------ testing

const dry = ref({ index: 0 as number | -1, entity_id: '', to: '', skip: false })
const replayDays = ref(1)
const results = ref<{ dry: DryRunResult | string | null; replay: ReplayResult | string | null }>({ dry: null, replay: null })
const testing = computed(() => busy.is('dry') || busy.is('replay'))
const openRun = ref<number | null>(null)

function dryRun() {
  if (testing.value) return
  return busy.run('dry', async () => {
    const t = dry.value
    const trigger = t.index < 0 ? { index: 99999 } : { index: t.index, entity_id: t.entity_id || undefined, to: t.to || undefined, skip_conditions: t.skip }
    results.value.dry = await store.dryRun({ automation: { ...doc.value, id: effectiveId.value || 'draft' }, trigger: t.index < 0 ? { skip_conditions: t.skip } : trigger })
  })
}

function replay() {
  if (testing.value) return
  return busy.run('replay', async () => {
    openRun.value = null
    const end = new Date()
    const start = new Date(end.getTime() - replayDays.value * 86400_000)
    results.value.replay = await store.replay({ automation: { ...doc.value, id: effectiveId.value || 'draft' }, start: start.toISOString(), end: end.toISOString() })
  })
}

// ------------------------------------------------------------------ runs and versions

const traceList = ref<TraceSummary[]>([])
const openTrace = ref<Trace | null>(null)
const moreTraces = ref(false)
const tracesBusy = ref(false)
let traceRevision = 0
async function loadTraces() {
  if (!detail.value) return
  const id = detail.value.id
  const revision = ++traceRevision
  tracesBusy.value = true
  try {
    const traces = await store.traces(id)
    if (revision !== traceRevision || detail.value?.id !== id) return
    traceList.value = traces
    moreTraces.value = traces.length >= TRACE_PAGE
  } catch (e) {
    if (revision === traceRevision) moreTraces.value = false
    toasts.push(e instanceof Error ? e.message : String(e), 'error')
  } finally { if (revision === traceRevision) tracesBusy.value = false }
}
async function loadOlderTraces() {
  const last = traceList.value.at(-1)
  if (!detail.value || !last || tracesBusy.value) return
  const id = detail.value.id
  const revision = traceRevision
  tracesBusy.value = true
  try {
    const older = await store.traces(id, last.run_id)
    if (revision !== traceRevision || detail.value?.id !== id) return
    const fresh = older.filter(t => !traceList.value.some(x => x.run_id === t.run_id))
    traceList.value = [...traceList.value, ...fresh]
    moreTraces.value = older.length >= TRACE_PAGE && fresh.length > 0
  } catch (e) {
    if (revision === traceRevision) moreTraces.value = false
    toasts.push(e instanceof Error ? e.message : String(e), 'error')
  } finally { if (revision === traceRevision) tracesBusy.value = false }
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

const versionList = ref<Version[]>([])
const comparing = ref<number | null>(null)
async function loadVersions() {
  if (!detail.value) return
  versionList.value = await store.versions(detail.value.id)
}
function restore(v: Version) {
  doc.value = strip(v.config)
  view.value = 'visual'
  toasts.push(tr('aue.restored'))
}
const versionDiff = computed(() => (comparing.value === null || !versionList.value[comparing.value] ? [] : lineDiff(pretty(strip(versionList.value[comparing.value]!.config)), pretty(doc.value))))

watch(panel, (p) => {
  if (p === 'runs') loadTraces()
  if (p === 'versions') loadVersions()
})

const statusLine = computed(() => {
  const d = detail.value
  if (!d) return tr('ed.not_saved')
  if (!d.live) return tr('aue.st_not_live')
  if (d.proposed) return tr('aue.st_proposed')
  if (!d.enabled) return stateWord('off')
  return d.status?.last_triggered ? tr('aue.st_on_ran', { when: ago(d.status.last_triggered) }) : tr('aue.st_on_never')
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

    <RouterLink to="/automations" class="back"><Icon name="chevron" :size="16" class="flip" />{{ tr('nav.automations') }}</RouterLink>
    <h1 class="visually-hidden">{{ doc.alias || tr('rt.automation') }}</h1>

    <div v-if="loadError" class="unsupported" role="alert">
      <Icon name="alert" :size="26" />
      <div>
        <h2>{{ tr('aue.cant_open') }}</h2>
        <p>{{ loadError }}</p>
      </div>
    </div>

    <template v-else>
      <header class="head">
        <div class="title">
          <label class="visually-hidden" for="alias">{{ tr('nd.name') }}</label>
          <input id="alias" class="alias" :value="doc.alias ?? ''" :placeholder="tr('aue.name_ph')" @input="set('alias', ($event.target as HTMLInputElement).value)" />
          <p class="status">
            <span class="pill" :class="detail?.live ? (detail.enabled ? 'pill-on' : '') : 'pill-danger'">{{ statusLine }}</span>
            <span v-if="dirty" class="pill pill-accent">{{ tr('ed.unsaved') }}</span>
            <span v-if="checking" class="checking">{{ tr('ed.checking') }}</span>
          </p>
        </div>
        <div class="actions">
          <button v-if="detail?.live && !detail.proposed" type="button" class="switch" role="switch" :aria-checked="flipping ?? detail.enabled" :aria-label="tr('aue.turned_on')" :aria-busy="busy.is('toggle') || undefined" @click="toggle">
            <span class="knob"><span class="busy-spinner" :class="{ on: busy.is('toggle') }" aria-hidden="true"></span></span>
          </button>
          <button v-if="detail?.live && !detail.proposed" v-busy="busy.is('run')" type="button" class="btn btn-small" @click="runNow"><Icon name="play" :size="14" filled />{{ tr('aue.run_now') }}</button>
          <button v-if="detail" v-busy="busy.is('duplicate')" type="button" class="btn btn-small btn-ghost" :aria-label="tr('dup.duplicate')" :title="tr('dup.duplicate')" data-testid="automation-duplicate" @click="duplicate"><Icon name="copy" :size="16" /></button>
          <button v-if="detail" v-busy="busy.is('remove')" type="button" class="btn btn-small btn-ghost" :aria-label="tr('gen.delete')" data-testid="automation-delete" @click="remove"><Icon name="trash" :size="16" /></button>
          <button v-busy="busy.is('save')" type="button" class="btn btn-primary" :disabled="!!textError || (!dirty && !isNew && !editingPending)" @click="save">
            <Icon name="check" :size="16" />{{ errors.length ? tr('aue.save_pending') : tr('gen.save') }}
          </button>
        </div>
      </header>

      <!-- Banners: what saving will do, and work waiting elsewhere. -->
      <div v-if="detail?.proposed" class="banner info">
        <Icon name="shield" :size="20" />
        <p>
          {{ aroundLink(tr('aue.proposed', { token: detail.edited.token_name }), 'b')[0] }}<strong>{{ tr('aue.proposed_b', { user: detail.edited.user_name }) }}</strong>{{ aroundLink(tr('aue.proposed', { token: detail.edited.token_name }), 'b')[1] }}
        </p>
        <button type="button" class="btn btn-small btn-primary" @click="reviewing = detail.id">{{ tr('au.review') }}</button>
      </div>
      <div v-if="detail?.live && missingItems(detail.missing).length" class="banner warn" role="status">
        <Icon name="alert" :size="20" />
        <p>
          <strong>{{ tr('aue.attention_label') }}</strong> {{ missingText(detail.missing) }}. {{ tr('aue.attention_rest', { count: missingItems(detail.missing).length }) }}
        </p>
      </div>
      <div v-if="editingPending && detail?.pending" class="banner warn" role="status">
        <Icon name="alert" :size="20" />
        <p v-if="detail.live">
          {{ aroundLink(tr('aue.editing_pending', { user: detail.pending.edited.user_name, when: ago(detail.pending.edited.at) }), 'b')[0]
          }}<strong>{{ tr('aue.editing_pending_b') }}</strong
          >{{ aroundLink(tr('aue.editing_pending', { user: detail.pending.edited.user_name, when: ago(detail.pending.edited.at) }), 'b')[1] }}
        </p>
        <p v-else>
          <strong>{{ tr('aue.not_live_b') }}</strong> {{ tr('aue.not_live_rest', { when: ago(detail.pending.edited.at) }) }}
        </p>
        <button v-if="detail.live" type="button" class="btn btn-small" @click="editLive">{{ tr('aue.edit_live') }}</button>
        <button v-busy="busy.is('discard')" type="button" class="btn btn-small btn-ghost" @click="discardPending">{{ tr('aue.discard') }}</button>
      </div>
      <div v-else-if="detail?.pending" class="banner" role="status">
        <Icon name="edit" :size="20" />
        <p>{{ tr('aue.pending_other', { user: detail.pending.edited.user_name, when: ago(detail.pending.edited.at) }) }}</p>
        <button v-if="detail.pending.visible" type="button" class="btn btn-small" @click="editPending">{{ tr('aue.edit_instead') }}</button>
        <button v-if="detail.pending.visible && detail.pending.edited.via !== 'websocket'" type="button" class="btn btn-small btn-primary" @click="reviewing = detail.id">{{ tr('au.review') }}</button>
      </div>

      <div class="layout">
        <div class="main">
          <div class="viewbar">
            <div class="tabs" role="tablist" v-roving :aria-label="tr('ed.view')">
              <button role="tab" type="button" class="tab" :aria-selected="view === 'visual'" @click="show('visual')"><Icon name="list" :size="16" />{{ tr('ed.visual') }}</button>
              <button role="tab" type="button" class="tab" :aria-selected="view === 'text'" @click="show('text')"><Icon name="code" :size="16" />JSON</button>
              <button role="tab" type="button" class="tab" data-testid="automation-yaml" :aria-selected="view === 'yaml'" @click="show('yaml') && markSeen('yaml-editor')"><Icon name="code" :size="16" />YAML<NewPip :ids="['yaml-editor']" /></button>
            </div>
          </div>

          <template v-if="view === 'visual'">
            <SectionEditor v-for="s in sections" :key="s" :section="s" :blocks="blocks(doc, s)" :problems="problems" :name="name" @update="setBlocks(s, $event)" />

            <details class="more" :open="isNew">
              <summary>{{ tr('aue.more') }}</summary>
              <div class="more-grid">
                <label class="field">
                  <span>{{ tr('ed.id') }}</span>
                  <input
                    class="input mono"
                    :value="isNew ? effectiveId : id"
                    :disabled="!isNew"
                    @input="(id = ($event.target as HTMLInputElement).value), (idTouched = true)"
                  />
                  <small class="help">{{ isNew ? tr('aue.id_hint') : tr('ed.id_fixed') }}</small>
                </label>
                <label class="field">
                  <span>{{ tr('spe.mode') }}</span>
                  <select class="input" :value="doc.mode ?? 'single'" @change="set('mode', ($event.target as HTMLSelectElement).value)">
                    <option value="single">{{ tr('aue.single') }}</option>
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
                  <span>{{ tr('spe.variables') }}</span>
                  <textarea class="input mono" rows="3" placeholder='{"room": "living_room"}' :value="variablesText" @input="onVariables(($event.target as HTMLTextAreaElement).value)"></textarea>
                  <small v-if="variablesError" class="bad">{{ variablesError }}</small>
                  <small v-else class="help">{{ tr('aue.variables_hint') }}</small>
                </label>
              </div>
            </details>
          </template>

          <div v-else class="textview">
            <CodeEditor :model-value="text" :format="view === 'yaml' ? 'yaml' : 'json'" :error="textError" :label="view === 'yaml' ? tr('aue.yaml') : tr('aue.json')" @update:model-value="onText" />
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
            <button role="tab" type="button" class="tab" :aria-selected="panel === 'test'" @click="panel = 'test'">{{ tr('aue.test') }}</button>
            <button role="tab" type="button" class="tab" :aria-selected="panel === 'runs'" :disabled="!detail" @click="panel = 'runs'">{{ tr('spe.runs') }}</button>
            <button role="tab" type="button" class="tab" :aria-selected="panel === 'versions'" :disabled="!detail" @click="panel = 'versions'">{{ tr('aue.versions') }}</button>
          </div>

          <!-- Check: problems and permissions -->
          <section v-if="panel === 'check'" class="card">
            <p v-if="!errors.length" class="ok"><Icon name="check" :size="18" />{{ warnings.length ? tr('ed.ok_warnings') : tr('aue.ok') }}</p>
            <p v-else class="bad-line"><Icon name="alert" :size="18" />{{ tr(detail?.live ? 'aue.problems_live' : 'aue.problems', { count: errors.length }) }}</p>
            <ul v-if="problems.length" class="plist">
              <li v-for="p in problems" :key="p.path + p.message" :data-severity="p.severity">
                <strong>{{ pathLabel(p.path) }}</strong>
                <span>{{ p.message }}</span>
              </li>
            </ul>
            <p v-if="generalProblems(problems).length && view === 'visual'" class="help">{{ tr('aue.on_block') }}</p>
            <h3><Icon name="shield" :size="16" />{{ tr('spe.runs_with') }}</h3>
            <p class="help">{{ tr('aue.runs_with_hint') }}</p>
            <div class="chips">
              <ScopeChip v-for="s in scopes" :key="s" :scope="s" :data-missing="missing.includes(s) || undefined" />
              <span v-if="!scopes.length" class="help">{{ tr('ed.scopes_later') }}</span>
            </div>
            <p v-if="missing.length" class="bad-line"><Icon name="alert" :size="16" />{{ tr('aue.lacks', { scopes: missing.join(', ') }) }}</p>
          </section>

          <!-- Test: dry run and replay -->
          <section v-else-if="panel === 'test'" class="card">
            <h3><Icon name="play" :size="16" />{{ tr('aue.dry') }}</h3>
            <p class="help">{{ tr('aue.dry_hint') }}</p>
            <div class="form">
              <label class="field">
                <span>{{ tr('aue.pretend') }}</span>
                <select v-model.number="dry.index" class="input">
                  <option v-for="(t, i) in blocks(doc, 'triggers')" :key="i" :value="i">{{ describeTrigger(t, name) }}</option>
                  <option :value="-1">{{ tr('aue.by_hand') }}</option>
                </select>
              </label>
              <div v-if="dry.index >= 0" class="row2">
                <label class="field"><span>{{ tr('aue.entity') }}</span><input v-model="dry.entity_id" class="input" list="runewatt-entity-ids" :placeholder="tr('aue.as_trigger')" /></label>
                <label class="field"><span>{{ tr('aue.changed_to') }}</span><input v-model="dry.to" class="input" :placeholder="tr('aue.as_trigger')" /></label>
              </div>
              <label class="check"><input v-model="dry.skip" type="checkbox" />{{ tr('aue.skip') }}</label>
              <button v-busy="busy.is('dry')" type="button" class="btn btn-small btn-primary" :disabled="busy.is('replay')" @click="dryRun">{{ tr('aue.dry') }}</button>
            </div>
            <p v-if="typeof results.dry === 'string'" class="bad-line" role="alert">{{ results.dry }}</p>
            <TraceView v-else-if="results.dry" :trace="results.dry.trace" class="result" />

            <h3 class="gap"><Icon name="restart" :size="16" />{{ tr('aue.replay_title') }}</h3>
            <p class="help">{{ tr('aue.replay_hint') }}</p>
            <div class="form inline">
              <select v-model.number="replayDays" class="input" :aria-label="tr('aue.how_far')">
                <option :value="1">{{ tr('aue.last_24h') }}</option>
                <option :value="3">{{ tr('aue.last_days', { count: 3 }) }}</option>
                <option :value="7">{{ tr('aue.last_days', { count: 7 }) }}</option>
              </select>
              <button v-busy="busy.is('replay')" type="button" class="btn btn-small btn-primary" :disabled="busy.is('dry')" @click="replay">{{ tr('aue.replay') }}</button>
            </div>
            <p v-if="typeof results.replay === 'string'" class="bad-line" role="alert">{{ results.replay }}</p>
            <div v-else-if="results.replay" class="replay result">
              <p class="big">
                <template v-for="(p, i) in slotted(tr('aue.fired', { count: results.replay.report.fired }))" :key="i">
                  <strong v-if="p.slot === 'n'" class="num">{{ results.replay.report.fired }}</strong>
                  <strong v-else-if="p.slot === 'ran'" class="num">{{ results.replay.report.would_run }}</strong>
                  <template v-else>{{ p.text }}</template>
                </template>
              </p>
              <p class="help">
                {{ tr('aue.replayed', { changes: results.replay.report.changes.toLocaleString(locale), count: results.replay.entities.length }) }}
                <template v-if="results.replay.report.simulated">{{ tr('aue.simulated', { count: results.replay.report.simulated }) }}</template>
              </p>
              <ul v-if="results.replay.report.notes.length" class="notes">
                <li v-for="n in results.replay.report.notes" :key="n">{{ n }}</li>
              </ul>
              <ol class="runs">
                <li v-for="(t, i) in results.replay.report.runs" :key="t.run_id">
                  <button type="button" class="run" :aria-expanded="openRun === i" @click="openRun = openRun === i ? null : i">
                    <span class="pill" :class="OUTCOME_PILL[t.outcome]">{{ outcomeWord(t.outcome) }}</span>
                    <time class="when" :datetime="t.started">{{ new Date(t.started).toLocaleString(locale, { weekday: 'short', hour: '2-digit', minute: '2-digit' }) }}</time>
                    <span class="rdesc">{{ t.trigger.description }}</span>
                  </button>
                  <TraceView v-if="openRun === i" :trace="t" compact class="nested" />
                </li>
              </ol>
              <p v-if="results.replay.report.truncated" class="help">{{ tr('aue.truncated', { count: results.replay.report.runs.length }) }}</p>
            </div>
          </section>

          <!-- Runs -->
          <section v-else-if="panel === 'runs'" class="card">
            <div class="row-head">
              <h3>{{ tr('spe.last_runs') }}</h3>
              <button v-busy="busy.is('traces')" type="button" class="btn btn-small btn-ghost" @click="busy.run('traces', loadTraces)"><Icon name="restart" :size="14" />{{ common('action.refresh') }}</button>
            </div>
            <ol v-if="traceList.length" class="runs">
              <li v-for="t in traceList" :key="t.run_id">
                <button type="button" class="run" :aria-expanded="openTrace?.run_id === t.run_id" :aria-busy="busy.is(`trace:${t.run_id}`) || undefined" @click="openTrace?.run_id === t.run_id ? (openTrace = null) : showTrace(t.run_id)">
                  <span class="pill" :class="OUTCOME_PILL[t.outcome]">{{ outcomeWord(t.outcome) }}</span>
                  <time class="when" :datetime="t.started">{{ ago(t.started) }}</time>
                  <span class="rdesc">{{ t.trigger.description }}</span>
                  <span class="busy-spinner" :class="{ on: busy.is(`trace:${t.run_id}`) }" aria-hidden="true"></span>
                </button>
                <TraceView v-if="openTrace?.run_id === t.run_id" :trace="openTrace" class="nested" />
              </li>
            </ol>
            <InfiniteScroll v-if="traceList.length && moreTraces" :cursor="traceList.at(-1)?.run_id ?? null" :busy="tracesBusy" @load="loadOlderTraces" />
            <p v-if="!traceList.length" class="help">{{ tr('aue.no_runs') }}</p>
          </section>

          <!-- Versions -->
          <section v-else class="card">
            <h3>{{ tr('aue.earlier') }}</h3>
            <ol v-if="versionList.length" class="versions">
              <li v-for="(v, i) in versionList" :key="i">
                <div>
                  <p class="vtitle">{{ v.config.alias }}</p>
                  <p class="help">{{ tr('aue.via', { user: v.edited.user_name, via: v.edited.via, when: ago(v.edited.at) }) }}</p>
                </div>
                <button type="button" class="btn btn-small btn-ghost" :aria-pressed="comparing === i" @click="comparing = comparing === i ? null : i">{{ tr('aue.compare') }}</button>
                <button type="button" class="btn btn-small" @click="restore(v)">{{ tr('aue.restore') }}</button>
                <pre v-if="comparing === i" class="lines"><span v-for="(l, j) in versionDiff" :key="j" :data-op="l.op">{{ l.op }} {{ l.text }}
</span></pre>
              </li>
            </ol>
            <p v-else class="help">{{ tr('aue.no_versions') }}</p>
          </section>
        </aside>
      </div>
    </template>

    <ReviewSheet :id="reviewing" @close="reviewing = null" @done="(reviewing = null), load()" />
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
.switch {
  width: 46px;
  height: 28px;
  border-radius: var(--radius-pill);
  background: var(--control-off);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--control-edge);
  position: relative;
  transition: background-color 200ms;
}
.switch[aria-checked='true'] {
  background: var(--switch-on-bg);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--switch-on-edge), var(--control-glow, 0 0 transparent);
}
.knob {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 22px;
  height: 22px;
  border-radius: var(--radius-dot);
  background: var(--control-knob);
  color: var(--control-off);
  display: grid;
  place-items: center;
  font-size: 14px;
  transition: transform 220ms var(--ease-spring);
}
.switch[aria-checked='true'] .knob {
  transform: translateX(18px);
  background: var(--switch-on-knob);
  color: var(--control-on);
  box-shadow: var(--knob-glow, none);
}
.banner {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  margin-top: 16px;
  padding: 12px 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
}
.banner p {
  flex: 1;
  min-width: 240px;
  font-size: var(--t-s);
}
.banner.warn {
  background: var(--warn-soft);
  border-color: color-mix(in oklab, var(--warn) 40%, transparent);
}
.banner.info {
  background: var(--accent-soft);
  border-color: color-mix(in oklab, var(--accent) 40%, transparent);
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
.card h3.gap {
  margin-top: 14px;
  padding-top: 14px;
  border-top: 1px solid var(--line);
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
.chips [data-missing] {
  outline: 2px solid var(--danger);
}
.form {
  display: grid;
  gap: 10px;
}
.form.inline {
  grid-template-columns: 1fr auto;
}
.row2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.check {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
}
.check input {
  width: 18px;
  height: 18px;
}
.form .btn {
  justify-self: start;
}
.result {
  margin-top: 6px;
  padding: 12px;
  border-radius: var(--radius-s);
  background: var(--bg);
}
.big {
  font-size: var(--t-m);
}
.notes {
  margin: 0;
  padding-left: 18px;
  font-size: var(--t-xs);
  color: var(--warn);
}
.more {
  margin-top: 8px;
}
.runs,
.versions {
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
.versions li {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto auto;
  align-items: center;
  gap: 6px;
  padding: 8px 0;
  border-bottom: 1px solid var(--line);
}
.vtitle {
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.lines {
  grid-column: 1 / -1;
  margin: 4px 0 0;
  padding: 8px 0;
  border-radius: var(--radius-s);
  background: var(--bg);
  font-size: var(--t-xs);
  max-height: 300px;
  overflow: auto;
}
.lines span {
  display: block;
  padding: 0 10px;
  white-space: pre-wrap;
}
.lines span[data-op='+'] {
  background: color-mix(in oklab, var(--on) 16%, transparent);
}
.lines span[data-op='-'] {
  background: var(--danger-soft);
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
