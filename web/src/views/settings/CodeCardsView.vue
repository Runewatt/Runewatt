<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import Sheet from '@/components/Sheet.vue'
import CodeFrame from '@/codecards/CodeFrame.vue'
import { MAX_CONFIG, matching, validateCodeCard, widened, type CodeCard } from '@/codecards/model'
import { EXAMPLES, type CodeCardExample } from '@/codecards/examples'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { useToasts } from '@/stores/toasts'
import { useBusy, vBusy } from '@/composables/busy'
import { slotted, t as tr, type Key } from '@/i18n'

// Settings › Code cards (docs/code-cards.md, step 6): write a card, try it, and say what it may
// read and call. Saving a card that may see or do more than before asks first.
const hass = useHass()
const settings = useServerSettings()
const toasts = useToasts()

const live = computed(() => hass.mode === 'live' && !!hass.conn)
const cards = ref<CodeCard[]>([])
const loaded = ref(false)
const loadError = ref('')
/** Settings › Server › Code cards; null until known. */
const enabled = computed(() => {
  const s = settings.view?.settings.find((x) => x.key === 'code_cards')
  return s ? s.value === true : null
})

interface Draft {
  id: string
  name: string
  height: number
  reads: string
  calls: string
  source: string
}
const draft = ref<Draft | null>(null)
/** The card as saved, or null for one not saved yet. */
const original = ref<CodeCard | null>(null)
const saving = ref(false)
const busy = useBusy()

const lines = (s: string) =>
  s
    .split('\n')
    .map((l) => l.trim())
    .filter(Boolean)
const candidate = computed(() => {
  const d = draft.value
  return d ? { id: d.id.trim(), name: d.name, source: d.source, reads: lines(d.reads), calls: lines(d.calls), height: d.height } : null
})
const check = computed(() => (candidate.value ? validateCodeCard(candidate.value) : null))
const errors = computed(() => (check.value && !check.value.ok ? check.value.errors : []))
const dirty = computed(() => {
  const c = candidate.value
  const o = original.value
  if (!c) return false
  if (!o) return true
  return c.name !== o.name || c.source !== o.source || c.height !== o.height || c.reads.join('\n') !== o.reads.join('\n') || c.calls.join('\n') !== o.calls.join('\n')
})
const entityIds = computed(() => hass.entityList.map((e) => e.entity_id))
const readCounts = computed(() => (candidate.value?.reads ?? []).map((g) => ({ glob: g, n: matching(g, entityIds.value).length })))

async function load() {
  if (!live.value) return
  try {
    const list = await hass.conn!.sendMessagePromise<CodeCard[]>({ type: 'runewatt/code_cards/list' })
    cards.value = list.sort((a, b) => a.name.localeCompare(b.name))
    loadError.value = ''
  } catch (e) {
    loadError.value = e instanceof Error ? e.message : tr('cc.no_server')
  } finally {
    loaded.value = true
  }
}

/** A new card, from an example: the example's id, or the next free `<id>-2`, `<id>-3`… */
function newCard(from: CodeCardExample = EXAMPLES[0]!) {
  if (dirty.value && !confirm(tr('cc.leave'))) return
  const taken = new Set(cards.value.map((c) => c.id))
  let id = from.id
  for (let n = 2; taken.has(id); n++) id = `${from.id}-${n}`
  original.value = null
  draft.value = { id, name: from.name, height: from.height, reads: from.reads.join('\n'), calls: from.calls.join('\n'), source: from.source }
}
function edit(c: CodeCard) {
  if (draft.value && original.value?.id !== c.id && dirty.value && !confirm(tr('cc.leave'))) return
  original.value = c
  draft.value = { id: c.id, name: c.name, height: c.height, reads: c.reads.join('\n'), calls: c.calls.join('\n'), source: c.source }
  previewSource.value = c.source
  previewKey.value++
}
function close() {
  if (dirty.value && !confirm(tr('cc.leave'))) return
  draft.value = null
  original.value = null
}

// ---- saving, and asking first when the card may see or do more ----
const asking = ref<{ reads: string[]; calls: string[] } | null>(null)
function save() {
  if (!check.value?.ok || saving.value) return
  const more = widened(original.value, check.value.value)
  if (more.reads.length || more.calls.length) asking.value = more
  else void store()
}
async function store() {
  asking.value = null
  if (!check.value?.ok || saving.value) return
  saving.value = true
  try {
    const saved = await hass.conn!.sendMessagePromise<CodeCard>({ type: 'runewatt/code_cards/save', card: check.value.value })
    cards.value = [...cards.value.filter((c) => c.id !== saved.id), saved].sort((a, b) => a.name.localeCompare(b.name))
    original.value = saved
    toasts.push(tr('cc.saved', { name: saved.name }), 'success')
    run()
  } catch (e) {
    toasts.push(e instanceof Error ? e.message : String(e), 'error')
  } finally {
    saving.value = false
  }
}
async function remove(c: CodeCard) {
  if (!confirm(tr('cc.confirm_delete', { name: c.name }))) return
  try {
    await hass.conn!.sendMessagePromise({ type: 'runewatt/code_cards/delete', card_id: c.id })
    cards.value = cards.value.filter((x) => x.id !== c.id)
    if (original.value?.id === c.id) {
      draft.value = null
      original.value = null
    }
  } catch (e) {
    toasts.push(e instanceof Error ? e.message : String(e), 'error')
  }
}

// ---- the preview: the source being written, with the saved card's token ----
const previewKey = ref(0)
const previewSource = ref('')
const previewConfig = ref('{}')
const config = computed<{ value?: Record<string, unknown>; error?: string }>(() => {
  const t = previewConfig.value.trim()
  if (!t) return { value: {} }
  try {
    const v = JSON.parse(t) as unknown
    if (typeof v !== 'object' || !v || Array.isArray(v)) return { error: tr('cc.cfg_object', { example: '{"room": "kitchen"}' }) }
    if (new TextEncoder().encode(JSON.stringify(v)).length > MAX_CONFIG) return { error: tr('cc.cfg_size', { max: MAX_CONFIG }) }
    return { value: v as Record<string, unknown> }
  } catch (e) {
    return { error: (e as Error).message }
  }
})
function run() {
  if (!draft.value) return
  previewSource.value = draft.value.source
  previewKey.value++
}

// What a card can use: each line's sentence, and the code its slots show.
const API: Key[] = ['cc.api_states', 'cc.api_on', 'cc.api_render', 'cc.api_call', 'cc.api_config']
const CODE: Record<string, string> = {
  states: 'rw.states',
  shape: '{entity_id, state, attributes, last_changed, last_updated}',
  on: 'rw.on(fn)',
  fn: 'fn',
  render: 'rw.render(tree)',
  h: 'rw.h(tag, props, ...children)',
  onClick: 'onClick',
  call: 'rw.call(service, target, data)',
  config: 'rw.config',
  theme: 'rw.theme',
  size: 'rw.size',
}

onMounted(() => {
  void load()
  if (live.value && !settings.view) void settings.refresh()
})
</script>

<template>
  <div class="codecards">
    <section v-if="!live" class="card">
      <p class="hint" data-testid="code-cards-demo">{{ tr('cc.demo') }}</p>
    </section>

    <template v-else>
      <p v-if="enabled === false" class="banner" role="status" data-testid="code-cards-off">
        <Icon name="alert" :size="18" />
        <span>
          <template v-for="(part, i) in slotted(tr('cc.off'))" :key="i"
            ><RouterLink v-if="part.slot" to="/settings/server">{{ tr('cc.off_link') }}</RouterLink><template v-else>{{ part.text }}</template></template
          >
        </span>
      </p>

      <section class="card" :aria-label="tr('cc.yours')">
        <div class="head">
          <h2>{{ tr('settings.page.code_cards') }}</h2>
          <button type="button" class="btn btn-primary" data-testid="code-card-new" @click="newCard()"><Icon name="plus" :size="18" />{{ tr('cc.new') }}</button>
        </div>
        <p class="hint">
          {{ tr('cc.intro') }}
        </p>
        <div class="examples">
          <span class="hint">{{ tr('cc.example') }}</span>
          <button v-for="x in EXAMPLES" :key="x.id" type="button" class="btn btn-small" :title="x.blurb" :data-example="x.id" @click="newCard(x)">{{ x.name }}</button>
        </div>
        <p v-if="loadError" class="err" role="alert">{{ loadError }}</p>
        <p v-else-if="loaded && !cards.length" class="hint">{{ tr('cc.none') }}</p>
        <ul v-else class="list">
          <li v-for="c in cards" :key="c.id" :class="{ on: original?.id === c.id }" :data-card="c.id">
            <button type="button" class="pick" @click="edit(c)">
              <span class="cn">{{ c.name }}</span>
              <span class="cid">{{ c.id }}</span>
            </button>
            <span class="grants">{{ tr('cc.grants', { reads: c.reads.length, calls: c.calls.length }) }}</span>
            <button v-busy="busy.is(`delete:${c.id}`)" type="button" class="icon-btn" :aria-label="tr('hp.delete_x', { name: c.name })" @click="busy.run(`delete:${c.id}`, () => remove(c))"><Icon name="trash" :size="18" /></button>
          </li>
        </ul>
      </section>

      <section v-if="draft" class="card editor" :aria-label="original ? tr('cc.edit_x', { name: original.name }) : tr('cc.new_label')">
        <div class="head">
          <h2>{{ original ? original.name : tr('cc.new') }}</h2>
          <button type="button" class="icon-btn" :aria-label="tr('cc.close_editor')" @click="close"><Icon name="close" :size="18" /></button>
        </div>
        <form class="form" @submit.prevent="save">
          <div class="row">
            <label class="field grow">
              <span>{{ tr('nd.name') }}</span>
              <input v-model="draft.name" class="input" maxlength="60" data-testid="code-card-name" />
            </label>
            <label class="field">
              <span>{{ tr('cc.id') }}</span>
              <input v-model="draft.id" class="input mono" maxlength="40" spellcheck="false" :readonly="!!original" :title="original ? tr('cc.id_kept') : ''" />
            </label>
            <label class="field">
              <span>{{ tr('cc.height') }}</span>
              <select v-model.number="draft.height" class="input">
                <option v-for="n in 6" :key="n" :value="n">{{ tr('cc.rows', { count: n }) }}</option>
              </select>
            </label>
          </div>
          <div class="row">
            <label class="field grow">
              <span>{{ tr('cc.reads') }}</span>
              <textarea v-model="draft.reads" class="input mono" rows="3" spellcheck="false" placeholder="light.*&#10;sensor.kitchen_temperature" data-testid="code-card-reads"></textarea>
              <span class="hint">
                <template v-for="(r, i) in readCounts" :key="r.glob">{{ i ? ', ' : '' }}{{ r.glob }}: {{ tr('cc.n_now', { count: r.n }) }}</template>
              </span>
            </label>
            <label class="field grow">
              <span>{{ tr('cc.calls') }}</span>
              <textarea v-model="draft.calls" class="input mono" rows="3" spellcheck="false" placeholder="light.toggle" data-testid="code-card-calls"></textarea>
              <span class="hint">{{ tr('cc.no_locks') }}</span>
            </label>
          </div>
          <label class="field">
            <span>{{ tr('cc.code') }}</span>
            <textarea v-model="draft.source" class="input mono source" rows="20" spellcheck="false" autocapitalize="off" autocomplete="off" data-testid="code-card-source"></textarea>
          </label>
          <details class="api">
            <summary>{{ tr('cc.api') }}</summary>
            <ul>
              <li v-for="k in API" :key="k">
                <template v-for="(part, i) in slotted(tr(k))" :key="i"
                  ><code v-if="part.slot">{{ CODE[part.slot] }}</code><template v-else>{{ part.text }}</template></template
                >
              </li>
            </ul>
          </details>

          <ul v-if="errors.length" class="err" role="alert" data-testid="code-card-errors">
            <li v-for="e in errors" :key="e">{{ e }}</li>
          </ul>
          <div class="foot">
            <span class="grow"></span>
            <button type="button" class="btn btn-ghost" @click="close">{{ tr('dr.close') }}</button>
            <button v-busy="saving" type="submit" class="btn btn-primary" :disabled="errors.length > 0 || (!dirty && !saving)" data-testid="code-card-save">{{ tr('gen.save') }}</button>
          </div>
        </form>

        <div class="preview-head">
          <h3>{{ tr('cc.preview') }}</h3>
          <button v-if="original" type="button" class="btn btn-small" data-testid="code-card-run" @click="run"><Icon name="play" :size="15" />{{ tr('cc.run') }}</button>
        </div>
        <p v-if="!original" class="hint">{{ tr('cc.save_first') }}</p>
        <template v-else>
          <p class="hint">{{ tr('cc.runs') }}</p>
          <div class="preview" :style="{ height: `calc(${draft.height} * 136px + ${draft.height - 1} * 12px)` }">
            <CodeFrame v-if="!config.error" :key="previewKey" :card-id="original.id" :source="previewSource" :config="config.value" :label="tr('cc.preview_of', { name: draft.name })" />
          </div>
          <label class="field">
            <span
              ><template v-for="(part, i) in slotted(tr('cc.cfg_label'))" :key="i"
                ><code v-if="part.slot">rw.config</code><template v-else>{{ part.text }}</template></template
              ></span
            >
            <input v-model="previewConfig" class="input mono" spellcheck="false" />
          </label>
          <p v-if="config.error" class="err">{{ config.error }}</p>
        </template>
      </section>
    </template>

    <Sheet :open="!!asking" labelledby="code-card-consent" @close="asking = null">
      <div v-if="asking" class="consent" data-testid="code-card-consent">
        <h2 id="code-card-consent">{{ tr('cc.more', { name: draft?.name || tr('cc.this_card') }) }}</h2>
        <p class="hint">{{ tr('cc.still') }}</p>
        <template v-if="asking.reads.length">
          <h3>{{ tr('cc.will_see') }}</h3>
          <ul>
            <li v-for="g in asking.reads" :key="g"><code>{{ g }}</code> <span class="hint">{{ tr('cc.n_now', { count: matching(g, entityIds).length }) }}</span></li>
          </ul>
        </template>
        <template v-if="asking.calls.length">
          <h3>{{ tr('cc.will_do') }}</h3>
          <ul>
            <li v-for="s in asking.calls" :key="s"><code>{{ s }}</code></li>
          </ul>
        </template>
        <div class="foot">
          <span class="grow"></span>
          <button type="button" class="btn btn-ghost" @click="asking = null">{{ tr('gen.cancel') }}</button>
          <button type="button" class="btn btn-primary" data-testid="code-card-allow" @click="store">{{ tr('cc.allow') }}</button>
        </div>
      </div>
    </Sheet>
  </div>
</template>

<style scoped>
.codecards {
  display: grid;
  gap: 20px;
}
.card {
  display: grid;
  gap: 12px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  font-size: var(--t-l);
}
.head,
.preview-head,
.foot,
.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
}
.head h2,
.preview-head h3 {
  flex: 1;
}
.row {
  align-items: flex-start;
}
.grow {
  flex: 1;
  min-width: 200px;
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.err {
  margin: 0;
  padding-left: 1.2em;
  color: var(--danger);
  font-size: var(--t-s);
}
p.err {
  padding-left: 0;
}
.banner {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  margin: 0;
  padding: 12px 16px;
  border-radius: var(--radius-m, 12px);
  background: color-mix(in oklab, var(--warn) 14%, var(--surface));
  border: 1px solid color-mix(in oklab, var(--warn) 40%, transparent);
  font-size: var(--t-s);
}
.examples {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 0;
  border-top: var(--outline);
}
.list li.on .cn {
  color: var(--accent);
}
.pick {
  flex: 1;
  display: flex;
  align-items: baseline;
  gap: 10px;
  padding: 6px 0;
  border: 0;
  background: none;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.cn {
  font-weight: var(--weight-label);
}
.cid,
.grants {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.cid {
  font-family: var(--font-mono, ui-monospace, monospace);
}
.form {
  display: grid;
  gap: 12px;
}
.mono {
  font-family: var(--font-mono, ui-monospace, monospace);
  font-size: 13px;
}
.source {
  min-height: 280px;
  line-height: 1.5;
  tab-size: 2;
  white-space: pre;
  resize: vertical;
}
.api {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.api ul {
  margin: 8px 0 0;
  padding-left: 1.2em;
  display: grid;
  gap: 4px;
}
.preview {
  display: flex;
  max-width: 440px;
  border-radius: var(--radius-l);
  background: var(--surface-2);
  border: var(--outline);
  overflow: hidden;
}
.consent {
  display: grid;
  gap: 10px;
  padding: 20px 24px;
}
.consent h3 {
  font-size: var(--t-m, 15px);
  margin-top: 6px;
}
.consent ul {
  margin: 0;
  padding-left: 1.2em;
  display: grid;
  gap: 4px;
}
</style>
