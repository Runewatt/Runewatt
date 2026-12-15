<script setup lang="ts">
import IconPicker from '@/components/IconPicker.vue'
// The scene editor: each entity and the state the scene puts it in, filled in by hand or from
// how things are now, problems shown as you type, and the permissions it takes. A scene with
// problems isn't saved, so what's saved always applies.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { RouterLink, onBeforeRouteLeave, useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import CodeEditor from '@/components/automations/CodeEditor.vue'
import { useCodeView } from '@/automations/codeView'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import ScopeChip from '@/components/settings/ScopeChip.vue'
import type { Problem } from '@/automations/types'
import { VALID_ID, ago, pretty, slugify } from '@/automations/model'
import type { SceneDoc, SceneSummary, SceneTarget } from '@/scenes/types'
import { sceneIdeas } from '@/scenes/ideas'
import { RESERVED_IDS, blankScene, canSet, describe, domainOf, entitiesOf, parseTarget, scenePathLabel, stateChoices, writeTarget, type Target } from '@/scenes/model'
import { useScenes } from '@/stores/scenes'
import { floorAreaIds, labelEntityIds, sortFloors } from '@/ha/floorsLabels'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { aroundLink, t as tr } from '@/i18n'
import { stateWord } from '@/utils/entity'
import { vRoving } from '@/composables/roving'
import { useBusy, vBusy } from '@/composables/busy'

const route = useRoute()
const router = useRouter()
const store = useScenes()
const hass = useHass()
const toasts = useToasts()

const isNew = computed(() => !route.params.id || route.params.id === 'new')
const id = ref('')
const detail = ref<SceneSummary | null>(null)
const loadError = ref('')
const doc = ref<SceneDoc>(blankScene())
const base = ref(pretty(doc.value))
const problems = ref<Problem[]>([])
const scopes = ref<string[]>([])
const checking = ref(false)
const busy = useBusy()
const { view, text, error: textError, show, edit: onText } = useCodeView(doc, (p) => strip(p as unknown as SceneDoc), (why) => toasts.push(why, 'error'))
const adding = ref('')
const addingArea = ref('')

const clone = <T,>(v: T): T => JSON.parse(JSON.stringify(v)) as T
const dirty = computed(() => pretty(doc.value) !== base.value)
const name = (eid: string) => (hass.entities[eid]?.attributes.friendly_name as string | undefined) ?? eid
const errors = computed(() => problems.value.filter((p) => p.severity === 'error'))
const warnings = computed(() => problems.value.filter((p) => p.severity === 'warning'))
const effectiveId = computed(() => (isNew.value ? id.value || slugify(String(doc.value.name ?? '')).replace(/^automation$/, 'scene') : id.value))
const rows = computed(() => entitiesOf(doc.value))
const settable = computed(() => hass.entityList.filter((e) => canSet(e.entity_id) && !(doc.value.entities ?? {})[e.entity_id]))
/** What a room, floor or label adds: the entities in it a scene can set. */
const inArea = (areaId: string) => (hass.areaGroups.groups.get(areaId) ?? []).map((e) => e.entity_id).filter(canSet)
const adderEntities = (key: string): string[] => {
  const [kind, id] = [key.slice(0, key.indexOf(':')), key.slice(key.indexOf(':') + 1)]
  if (kind === 'area') return inArea(id)
  if (kind === 'floor') return floorAreaIds(id, hass.areas).flatMap(inArea)
  if (kind === 'label') return labelEntityIds(id, hass.registry, hass.devices, hass.areas).filter((e) => hass.entities[e] && canSet(e))
  return []
}
const areasWithDevices = computed(() => hass.areas.filter((a) => inArea(a.area_id).length))
const floorsWithDevices = computed(() => sortFloors(hass.floors).filter((f) => adderEntities(`floor:${f.floor_id}`).length))
const labelsWithDevices = computed(() =>
  [...hass.labels].sort((a, b) => a.name.localeCompare(b.name)).filter((l) => adderEntities(`label:${l.label_id}`).length),
)

function strip(c: SceneDoc): SceneDoc {
  const { id: _id, ...rest } = clone(c)
  void _id
  return rest
}

// ------------------------------------------------------------------ loading

/** The suggestion `?idea=` names (see the Scenes page), made fresh from the house's entities. */
function fromIdea(): SceneDoc | null {
  const key = route.query.idea
  if (typeof key !== 'string') return null
  const { groups, ungrouped } = hass.areaGroups
  const idea = sceneIdeas({ areas: hass.areas, groups, ungrouped }).find((i) => i.key === key)
  return idea ? (JSON.parse(JSON.stringify(idea.doc)) as SceneDoc) : null
}

async function load() {
  loadError.value = ''
  if (isNew.value) {
    detail.value = null
    id.value = ''
    doc.value = fromIdea() ?? blankScene()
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
  const r = await store.validate(doc.value)
  if (mine !== seq) return
  checking.value = false
  problems.value = r.problems
  scopes.value = r.scopes ?? []
}

const rowProblems = (eid: string) => problems.value.filter((p) => p.path === `/entities/${eid}`)

// ------------------------------------------------------------------ editing

const set = (k: string, v: unknown) => {
  const next = { ...doc.value }
  if (v === undefined || v === '') delete next[k]
  else next[k] = v
  doc.value = next
}

function setEntities(next: Record<string, SceneTarget>) {
  doc.value = { ...doc.value, entities: next }
}

function targetOf(v: SceneTarget): Target | null {
  try {
    return parseTarget(v)
  } catch {
    return null
  }
}

/** Change one entity's state or attributes (kept in place, in order). */
function update(eid: string, change: (t: Target) => void) {
  const cur = targetOf((doc.value.entities ?? {})[eid]!) ?? { state: null, attributes: {} }
  const t: Target = { state: cur.state, attributes: { ...cur.attributes } }
  change(t)
  setEntities({ ...(doc.value.entities ?? {}), [eid]: writeTarget(t) })
}
function setAttr(eid: string, key: string, raw: string, scale = 1) {
  update(eid, (t) => {
    const n = Number(raw)
    if (raw === '' || Number.isNaN(n)) delete t.attributes[key]
    else t.attributes[key] = scale === 1 ? n : Math.round(n * scale * 100) / 100
  })
}

async function add(ids: string[]) {
  const fresh = ids.filter((e) => !(doc.value.entities ?? {})[e])
  if (!fresh.length) return
  const now = (await store.capture(fresh)) ?? {}
  // Ones the server couldn't see now still get a row, to fill in by hand.
  const next = { ...(doc.value.entities ?? {}) }
  for (const e of fresh) next[e] = now[e] ?? (stateChoices(domainOf(e))?.[0] ?? '')
  setEntities(next)
}
function addOne() {
  const e = adding.value.trim()
  if (!e) return
  if (!canSet(e)) {
    toasts.push(tr('se.cant_set', { domain: domainOf(e) || e }), 'error')
    return
  }
  return busy.run('add', async () => {
    await add([e])
    adding.value = ''
  })
}
function addArea() {
  const a = addingArea.value
  if (!a) return
  return busy.run('add-area', async () => {
    await add([...new Set(adderEntities(a))])
    addingArea.value = ''
  })
}

function removeRow(eid: string) {
  const { [eid]: _gone, ...rest } = doc.value.entities ?? {}
  void _gone
  setEntities(rest)
}

/** Fill these rows in from how the entities are now. */
function captureNow(ids: string[], key = 'capture') {
  if (!ids.length) return
  return busy.run(key, async () => {
    const now = await store.capture(ids)
    if (!now) return
    const next = { ...(doc.value.entities ?? {}) }
    for (const e of ids) if (now[e] !== undefined) next[e] = now[e]
    setEntities(next)
    toasts.push(ids.length === 1 ? tr('se.captured_one', { name: name(ids[0]!) }) : tr('se.captured'), 'success')
  })
}

// ------------------------------------------------------------------ saving

const idProblem = computed(() => {
  const sid = effectiveId.value
  if (!VALID_ID.test(sid)) return tr('ed.id_rule')
  if (RESERVED_IDS.includes(sid)) return tr('se.reserved', { id: sid })
  if (isNew.value && store.list.some((s) => s.id === sid)) return tr('se.exists', { id: sid })
  if (isNew.value && hass.entities[`scene.${sid}`]) return tr('ed.entity_exists', { entity: `scene.${sid}` })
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
      await router.replace(`/scenes/${sid}`)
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
      void router.push('/scenes')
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
      await router.push(`/scenes/${nid}`)
    }
  })
}

function activate() {
  const d = detail.value
  if (d) return busy.run('activate', () => store.activate({ entity_id: d.entity_id, name: d.config.name }))
}

onBeforeRouteLeave(() => (dirty.value ? confirm(tr('ed.leave')) : true))

const statusLine = computed(() => {
  const d = detail.value
  if (!d) return tr('ed.not_saved')
  const last = store.lastActivated(d)
  return last ? tr('sc.activated', { when: ago(last) }) : tr('sc.not_activated')
})

// Last, so everything load() resets already exists.
watch(() => route.params.id, load, { immediate: true })
</script>

<template>
  <div class="editor">
    <datalist id="runewatt-scene-entities">
      <option v-for="e in settable" :key="e.entity_id" :value="e.entity_id">{{ e.attributes.friendly_name }}</option>
    </datalist>

    <RouterLink to="/scenes" class="back"><Icon name="chevron" :size="16" class="flip" />{{ tr('nav.scenes') }}</RouterLink>
    <h1 class="visually-hidden">{{ doc.name || tr('rt.scene') }}</h1>

    <div v-if="loadError" class="unsupported" role="alert">
      <Icon name="alert" :size="26" />
      <div>
        <h2>{{ tr('se.cant_open') }}</h2>
        <p>{{ loadError }}</p>
      </div>
    </div>

    <template v-else>
      <header class="head">
        <div class="title">
          <label class="visually-hidden" for="scene-name">{{ tr('nd.name') }}</label>
          <input id="scene-name" class="alias" :value="doc.name ?? ''" :placeholder="tr('se.name_ph')" @input="set('name', ($event.target as HTMLInputElement).value)" />
          <p class="status">
            <span class="pill">{{ statusLine }}</span>
            <span v-if="detail" class="pill mono">{{ detail.entity_id }}</span>
            <span v-if="dirty" class="pill pill-accent">{{ tr('ed.unsaved') }}</span>
            <span v-if="checking" class="checking">{{ tr('ed.checking') }}</span>
          </p>
        </div>
        <div class="actions">
          <button v-if="detail" v-busy="busy.is('activate')" type="button" class="btn btn-small" data-testid="scene-activate" :title="dirty ? tr('ed.saved_version') : ''" @click="activate">
            <Icon name="sparkle" :size="14" />{{ tr('sc.activate') }}
          </button>
          <button v-if="detail" v-busy="busy.is('duplicate')" type="button" class="btn btn-small btn-ghost" :aria-label="tr('dup.duplicate')" :title="tr('dup.duplicate')" data-testid="scene-duplicate" @click="duplicate"><Icon name="copy" :size="16" /></button>
          <button v-if="detail" v-busy="busy.is('remove')" type="button" class="btn btn-small btn-ghost" :aria-label="tr('gen.delete')" data-testid="scene-delete" @click="remove"><Icon name="trash" :size="16" /></button>
          <button type="button" class="btn btn-primary" data-testid="scene-save" v-busy="busy.is('save')" :disabled="!!textError || errors.length > 0 || (!dirty && !isNew)" :title="errors.length ? tr('au.fix_first') : ''" @click="save">
            <Icon name="check" :size="16" />{{ tr('gen.save') }}
          </button>
        </div>
      </header>

      <div class="layout">
        <div class="main">
          <div class="viewbar">
            <div class="tabs" role="tablist" v-roving :aria-label="tr('ed.view')">
              <button role="tab" type="button" class="tab" :aria-selected="view === 'visual'" @click="show('visual')"><Icon name="list" :size="16" />{{ tr('ed.visual') }}</button>
              <button role="tab" type="button" class="tab" data-testid="scene-json" :aria-selected="view === 'text'" @click="show('text')"><Icon name="code" :size="16" />JSON</button>
              <button role="tab" type="button" class="tab" data-testid="scene-yaml" :aria-selected="view === 'yaml'" @click="show('yaml') && markSeen('yaml-editor')"><Icon name="code" :size="16" />YAML<NewPip :ids="['yaml-editor']" /></button>
            </div>
            <button v-if="view === 'visual' && rows.length" v-busy="busy.is('capture')" type="button" class="btn btn-small" data-testid="scene-capture" @click="captureNow(rows.map(([e]) => e))">
              <Icon name="restart" :size="14" />{{ tr('se.use_all') }}
            </button>
          </div>

          <template v-if="view === 'visual'">
            <section class="card">
              <h2>{{ tr('se.entities') }}</h2>
              <ul v-if="rows.length" class="rows">
                <li v-for="[eid, v] in rows" :key="eid" class="row" :data-entity="eid">
                  <div class="who">
                    <span class="ename">{{ name(eid) }}</span>
                    <span class="eid mono">{{ eid }}</span>
                    <span class="what">{{ describe(eid, v) }}</span>
                  </div>
                  <div class="controls">
                    <template v-if="targetOf(v)">
                      <label class="ctl">
                        <span class="visually-hidden">{{ tr('se.state_of', { name: name(eid) }) }}</span>
                        <select v-if="stateChoices(domainOf(eid))" class="input" data-state :value="targetOf(v)!.state ?? ''" @change="update(eid, (t) => (t.state = ($event.target as HTMLSelectElement).value))">
                          <option v-if="!stateChoices(domainOf(eid))!.includes(targetOf(v)!.state ?? '')" :value="targetOf(v)!.state ?? ''">{{ targetOf(v)!.state ?? tr('se.keep') }}</option>
                          <option v-for="s in stateChoices(domainOf(eid))" :key="s" :value="s">{{ stateWord(s) }}</option>
                        </select>
                        <input v-else class="input" data-state :value="targetOf(v)!.state ?? ''" @change="update(eid, (t) => (t.state = ($event.target as HTMLInputElement).value))" />
                      </label>
                      <label v-if="domainOf(eid) === 'light' && targetOf(v)!.state !== 'off'" class="ctl range">
                        <span>{{ tr('cs.brightness') }}</span>
                        <input type="range" min="1" max="255" data-brightness :value="Number(targetOf(v)!.attributes.brightness ?? 255)" @change="setAttr(eid, 'brightness', ($event.target as HTMLInputElement).value)" />
                      </label>
                      <label v-if="(domainOf(eid) === 'cover' || domainOf(eid) === 'valve') && targetOf(v)!.state !== 'closed'" class="ctl num">
                        <span>{{ tr('se.open_pct') }}</span>
                        <input class="input" type="number" min="0" max="100" :value="targetOf(v)!.attributes.current_position ?? ''" @change="setAttr(eid, 'current_position', ($event.target as HTMLInputElement).value)" />
                      </label>
                      <label v-if="(domainOf(eid) === 'climate' || domainOf(eid) === 'water_heater') && targetOf(v)!.state !== 'off'" class="ctl num">
                        <span>{{ tr('se.temperature') }}</span>
                        <input class="input" type="number" step="0.5" :value="targetOf(v)!.attributes.temperature ?? ''" @change="setAttr(eid, 'temperature', ($event.target as HTMLInputElement).value)" />
                      </label>
                      <label v-if="domainOf(eid) === 'media_player' && targetOf(v)!.state !== 'off'" class="ctl range">
                        <span>{{ tr('cs.volume') }}</span>
                        <input type="range" min="0" max="100" :value="Math.round(Number(targetOf(v)!.attributes.volume_level ?? 0) * 100)" @change="setAttr(eid, 'volume_level', ($event.target as HTMLInputElement).value, 0.01)" />
                      </label>
                    </template>
                    <button v-busy="busy.is(`capture:${eid}`)" type="button" class="btn btn-small btn-ghost" :aria-label="tr('se.use_one', { name: name(eid) })" :title="tr('se.use_title')" @click="captureNow([eid], `capture:${eid}`)"><Icon name="restart" :size="14" /></button>
                    <button type="button" class="btn btn-small btn-ghost" :aria-label="tr('se.remove', { name: name(eid) })" @click="removeRow(eid)"><Icon name="close" :size="14" /></button>
                  </div>
                  <p v-for="p in rowProblems(eid)" :key="p.message" class="rowp" :data-severity="p.severity">{{ p.message }}</p>
                </li>
              </ul>
              <p v-else class="help">{{ tr('se.empty') }}</p>
              <div class="adders">
                <form class="adder" @submit.prevent="addOne">
                  <label class="visually-hidden" for="scene-add">{{ tr('se.add_entity') }}</label>
                  <input id="scene-add" v-model="adding" class="input mono" list="runewatt-scene-entities" placeholder="light.living_room_lamp" data-testid="scene-add" />
                  <button v-busy="busy.is('add')" type="submit" class="btn btn-small" :disabled="!adding.trim()"><Icon name="plus" :size="14" />{{ tr('ed.add') }}</button>
                </form>
                <form v-if="areasWithDevices.length || labelsWithDevices.length" class="adder" @submit.prevent="addArea">
                  <label class="visually-hidden" for="scene-area">{{ tr('se.add_room') }}</label>
                  <select id="scene-area" v-model="addingArea" class="input" data-testid="scene-area">
                    <option value="">{{ tr('se.whole_room') }}</option>
                    <optgroup v-if="areasWithDevices.length" :label="tr('se.rooms')">
                      <option v-for="a in areasWithDevices" :key="a.area_id" :value="`area:${a.area_id}`">{{ a.name }}</option>
                    </optgroup>
                    <optgroup v-if="floorsWithDevices.length" :label="tr('se.floors')">
                      <option v-for="f in floorsWithDevices" :key="f.floor_id" :value="`floor:${f.floor_id}`">{{ f.name }}</option>
                    </optgroup>
                    <optgroup v-if="labelsWithDevices.length" :label="tr('se.labels')">
                      <option v-for="l in labelsWithDevices" :key="l.label_id" :value="`label:${l.label_id}`">{{ l.name }}</option>
                    </optgroup>
                  </select>
                  <button v-busy="busy.is('add-area')" type="submit" class="btn btn-small" :disabled="!addingArea"><Icon name="plus" :size="14" />{{ tr('ed.add') }}</button>
                </form>
              </div>
            </section>

            <details class="more" :open="isNew">
              <summary>{{ tr('se.id_icon') }}</summary>
              <div class="more-grid">
                <label class="field">
                  <span>{{ tr('ed.id') }}</span>
                  <input class="input mono" :value="isNew ? effectiveId : id" :disabled="!isNew" @input="id = ($event.target as HTMLInputElement).value" />
                  <small v-if="isNew && idProblem" class="bad">{{ idProblem }}</small>
                  <small v-else class="help">{{ isNew ? tr('se.id_hint') : tr('ed.id_fixed') }}</small>
                </label>
                <label class="field">
                  <span>{{ tr('ce.icon') }}</span>
                  <IconPicker :model-value="doc.icon" @update:model-value="set('icon', $event)" />
                </label>
              </div>
            </details>
          </template>

          <div v-else class="textview">
            <CodeEditor :model-value="text" :format="view === 'yaml' ? 'yaml' : 'json'" :error="textError" :label="view === 'yaml' ? tr('se.yaml') : tr('se.json')" @update:model-value="onText" />
            <p class="help">{{ aroundLink(tr('se.json_hint'), 'code')[0] }}<code>{"state": "on", "brightness": 120}</code>{{ aroundLink(tr('se.json_hint'), 'code')[1] }}</p>
          </div>
        </div>

        <aside class="side">
          <section class="card">
            <h2>{{ tr('ed.check') }}<span v-if="errors.length" class="badge">{{ errors.length }}</span></h2>
            <p v-if="!errors.length" class="ok"><Icon name="check" :size="18" />{{ warnings.length ? tr('ed.ok_warnings') : tr('ed.ok') }}</p>
            <p v-else class="bad-line"><Icon name="alert" :size="18" />{{ tr(detail ? 'ed.to_fix_live' : 'ed.to_fix', { count: errors.length }) }}</p>
            <ul v-if="problems.length" class="plist">
              <li v-for="p in problems" :key="p.path + p.message" :data-severity="p.severity">
                <strong>{{ scenePathLabel(p.path, name) }}</strong>
                <span>{{ p.message }}</span>
              </li>
            </ul>
            <h2><Icon name="shield" :size="16" />{{ tr('ed.it_needs') }}</h2>
            <p class="help">{{ tr('se.needs_hint') }}</p>
            <div class="chips">
              <ScopeChip v-for="s in scopes" :key="s" :scope="s" />
              <span v-if="!scopes.length" class="help">{{ tr('ed.scopes_later') }}</span>
            </div>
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
.layout {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 380px;
  gap: 28px;
  margin-top: 22px;
  align-items: start;
}
.main {
  display: grid;
  gap: 20px;
}
.viewbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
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
.card h2 {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-m);
}
.rows {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: 6px 14px;
  padding: 10px 0;
  border-top: 1px solid var(--line);
}
.row:first-child {
  border-top: 0;
}
.who {
  display: grid;
  min-width: 0;
}
.ename {
  font-weight: var(--weight-strong);
}
.eid {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  overflow: hidden;
  text-overflow: ellipsis;
}
.what {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.controls {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: 8px;
}
.ctl {
  display: grid;
  gap: 2px;
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.ctl .input {
  min-height: 38px;
  min-width: 120px;
}
.ctl.num .input {
  width: 96px;
  min-width: 0;
}
.ctl.range input {
  width: 130px;
}
.rowp {
  grid-column: 1 / -1;
  font-size: var(--t-s);
  color: var(--danger);
}
.rowp[data-severity='warning'] {
  color: var(--warn);
}
.adders {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  padding-top: 6px;
}
.adder {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 1;
  min-width: 260px;
}
.adder .input {
  flex: 1;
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
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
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
.mono,
.input.mono {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: var(--t-s);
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
@media (max-width: 640px) {
  .row {
    grid-template-columns: minmax(0, 1fr);
  }
  .controls {
    justify-content: flex-start;
  }
}
</style>
