<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import Sheet from '@/components/Sheet.vue'
import CodeFrame from '@/codecards/CodeFrame.vue'
import { DEFAULT_HEIGHT, MAX_CONFIG, matching, validateCodeCard, widened, type CodeCard } from '@/codecards/model'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { useToasts } from '@/stores/toasts'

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

const STARTER = `// rw.states holds the entities this card reads (Reads, below), and
// rw.on(draw) redraws it when they change. rw.config is what the dashboard
// hands it, and var(--rw-accent) and friends are the dashboard's colors.
function card(rw) {
  const draw = () => {
    const lights = Object.values(rw.states)
    const on = lights.filter((s) => s.state === 'on')
    rw.render(
      rw.h('div', { style: { display: 'grid', gap: '4px' } },
        rw.h('strong', { style: { fontSize: '32px' } }, \`\${on.length} of \${lights.length}\`),
        rw.h('span', { style: { color: 'var(--rw-muted)' } }, 'lights on'),
        on.length > 0 &&
          rw.h('button', { onClick: () => rw.call('light.turn_off', on.map((s) => s.entity_id)) }, 'Turn them off'),
      ),
    )
  }
  rw.on(draw)
  draw()
}
`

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
    loadError.value = e instanceof Error ? e.message : 'This server doesn’t keep code cards.'
  } finally {
    loaded.value = true
  }
}

function newCard() {
  if (dirty.value && !confirm('Leave without saving your changes?')) return
  const taken = new Set(cards.value.map((c) => c.id))
  let n = 1
  while (taken.has(`card-${n}`)) n++
  const id = `card-${n}`
  original.value = null
  draft.value = { id, name: 'Lights on', height: DEFAULT_HEIGHT, reads: 'light.*', calls: 'light.turn_off', source: STARTER }
}
function edit(c: CodeCard) {
  if (draft.value && original.value?.id !== c.id && dirty.value && !confirm('Leave without saving your changes?')) return
  original.value = c
  draft.value = { id: c.id, name: c.name, height: c.height, reads: c.reads.join('\n'), calls: c.calls.join('\n'), source: c.source }
  previewSource.value = c.source
  previewKey.value++
}
function close() {
  if (dirty.value && !confirm('Leave without saving your changes?')) return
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
  if (!check.value?.ok) return
  saving.value = true
  try {
    const saved = await hass.conn!.sendMessagePromise<CodeCard>({ type: 'runewatt/code_cards/save', card: check.value.value })
    cards.value = [...cards.value.filter((c) => c.id !== saved.id), saved].sort((a, b) => a.name.localeCompare(b.name))
    original.value = saved
    toasts.push(`Saved ${saved.name}`, 'success')
    run()
  } catch (e) {
    toasts.push(e instanceof Error ? e.message : String(e), 'error')
  } finally {
    saving.value = false
  }
}
async function remove(c: CodeCard) {
  if (!confirm(`Delete ${c.name}? Dashboards that show it will say it’s missing.`)) return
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
    if (typeof v !== 'object' || !v || Array.isArray(v)) return { error: 'Must be an object, like {"room": "kitchen"}.' }
    if (new TextEncoder().encode(JSON.stringify(v)).length > MAX_CONFIG) return { error: `Must be at most ${MAX_CONFIG} bytes.` }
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

onMounted(() => {
  void load()
  if (live.value && !settings.view) void settings.refresh()
})
</script>

<template>
  <div class="codecards">
    <section v-if="!live" class="card" aria-label="Code cards">
      <p class="hint" data-testid="code-cards-demo">Code cards are written and run on your own Runewatt server, so the demo doesn’t have them.</p>
    </section>

    <template v-else>
      <p v-if="enabled === false" class="banner" role="status" data-testid="code-cards-off">
        <Icon name="alert" :size="18" />
        <span>
          Code cards are a preview and are off. You can write them here, but they won’t run, here or on a dashboard, until
          <RouterLink to="/settings/server">Settings › Server › Code cards</RouterLink> is on.
        </span>
      </p>

      <section class="card" aria-label="Your code cards">
        <div class="head">
          <h2>Code cards</h2>
          <button type="button" class="btn btn-primary" data-testid="code-card-new" @click="newCard"><Icon name="plus" :size="18" />New card</button>
        </div>
        <p class="hint">
          Dashboard cards written in JavaScript. Each runs sandboxed, sees only the entities it lists under Reads, calls only the services under Calls, and
          never more than the person looking at it may. It can’t reach anything outside Runewatt.
        </p>
        <p v-if="loadError" class="err" role="alert">{{ loadError }}</p>
        <p v-else-if="loaded && !cards.length" class="hint">No code cards yet.</p>
        <ul v-else class="list">
          <li v-for="c in cards" :key="c.id" :class="{ on: original?.id === c.id }" :data-card="c.id">
            <button type="button" class="pick" @click="edit(c)">
              <span class="cn">{{ c.name }}</span>
              <span class="cid">{{ c.id }}</span>
            </button>
            <span class="grants">reads {{ c.reads.length }}, calls {{ c.calls.length }}</span>
            <button type="button" class="icon-btn" :aria-label="`Delete ${c.name}`" @click="remove(c)"><Icon name="trash" :size="18" /></button>
          </li>
        </ul>
      </section>

      <section v-if="draft" class="card editor" :aria-label="original ? `Edit ${original.name}` : 'New code card'">
        <div class="head">
          <h2>{{ original ? original.name : 'New card' }}</h2>
          <button type="button" class="icon-btn" aria-label="Close the editor" @click="close"><Icon name="close" :size="18" /></button>
        </div>
        <form class="form" @submit.prevent="save">
          <div class="row">
            <label class="field grow">
              <span>Name</span>
              <input v-model="draft.name" class="input" maxlength="60" data-testid="code-card-name" />
            </label>
            <label class="field">
              <span>Id</span>
              <input v-model="draft.id" class="input mono" maxlength="40" spellcheck="false" :readonly="!!original" :title="original ? 'A saved card keeps its id; dashboards use it.' : ''" />
            </label>
            <label class="field">
              <span>Height</span>
              <select v-model.number="draft.height" class="input">
                <option v-for="n in 6" :key="n" :value="n">{{ n }} {{ n === 1 ? 'row' : 'rows' }}</option>
              </select>
            </label>
          </div>
          <div class="row">
            <label class="field grow">
              <span>Reads, one entity or pattern a line</span>
              <textarea v-model="draft.reads" class="input mono" rows="3" spellcheck="false" placeholder="light.*&#10;sensor.kitchen_temperature" data-testid="code-card-reads"></textarea>
              <span class="hint">
                <template v-for="(r, i) in readCounts" :key="r.glob">{{ i ? ', ' : '' }}{{ r.glob }}: {{ r.n }} now</template>
              </span>
            </label>
            <label class="field grow">
              <span>Calls, one service a line</span>
              <textarea v-model="draft.calls" class="input mono" rows="3" spellcheck="false" placeholder="light.toggle" data-testid="code-card-calls"></textarea>
              <span class="hint">Locks, alarms, doors and the like can’t be called from code.</span>
            </label>
          </div>
          <label class="field">
            <span>Code</span>
            <textarea v-model="draft.source" class="input mono source" rows="20" spellcheck="false" autocapitalize="off" autocomplete="off" data-testid="code-card-source"></textarea>
          </label>
          <details class="api">
            <summary>What a card can use</summary>
            <ul>
              <li><code>rw.states</code>: each entity it reads, as <code>{entity_id, state, attributes, last_changed, last_updated}</code>.</li>
              <li><code>rw.on(fn)</code>: runs <code>fn</code> when states, size, theme or config change.</li>
              <li><code>rw.render(tree)</code> and <code>rw.h(tag, props, ...children)</code>: draw. Elements like div, span, button, input (range or checkbox), svg and canvas; handlers like <code>onClick</code>.</li>
              <li><code>rw.call(service, target, data)</code>: call one of its services. At most 20 in 10 seconds.</li>
              <li><code>rw.config</code>, <code>rw.theme</code>, <code>rw.size</code>: the dashboard’s options, its colors, and the card’s space.</li>
            </ul>
          </details>

          <ul v-if="errors.length" class="err" role="alert" data-testid="code-card-errors">
            <li v-for="e in errors" :key="e">{{ e }}</li>
          </ul>
          <div class="foot">
            <span class="grow"></span>
            <button type="button" class="btn btn-ghost" @click="close">Close</button>
            <button type="submit" class="btn btn-primary" :disabled="errors.length > 0 || saving || !dirty" data-testid="code-card-save">Save</button>
          </div>
        </form>

        <div class="preview-head">
          <h3>Preview</h3>
          <button v-if="original" type="button" class="btn btn-small" data-testid="code-card-run" @click="run"><Icon name="play" :size="15" />Run</button>
        </div>
        <p v-if="!original" class="hint">Save the card once to try it here.</p>
        <template v-else>
          <p class="hint">Runs the code above with what the saved card may read and call.</p>
          <div class="preview" :style="{ height: `calc(${draft.height} * 136px + ${draft.height - 1} * 12px)` }">
            <CodeFrame v-if="!config.error" :key="previewKey" :card-id="original.id" :source="previewSource" :config="config.value" :label="`Preview of ${draft.name}`" />
          </div>
          <label class="field">
            <span><code>rw.config</code> in the preview</span>
            <input v-model="previewConfig" class="input mono" spellcheck="false" />
          </label>
          <p v-if="config.error" class="err">{{ config.error }}</p>
        </template>
      </section>
    </template>

    <Sheet :open="!!asking" labelledby="code-card-consent" @close="asking = null">
      <div v-if="asking" class="consent" data-testid="code-card-consent">
        <h2 id="code-card-consent">Let {{ draft?.name || 'this card' }} do more?</h2>
        <p class="hint">Whoever looks at it still gets only what their own account may see and do.</p>
        <template v-if="asking.reads.length">
          <h3>It will see</h3>
          <ul>
            <li v-for="g in asking.reads" :key="g"><code>{{ g }}</code> <span class="hint">{{ matching(g, entityIds).length }} now</span></li>
          </ul>
        </template>
        <template v-if="asking.calls.length">
          <h3>It will be able to</h3>
          <ul>
            <li v-for="s in asking.calls" :key="s"><code>{{ s }}</code></li>
          </ul>
        </template>
        <div class="foot">
          <span class="grow"></span>
          <button type="button" class="btn btn-ghost" @click="asking = null">Cancel</button>
          <button type="button" class="btn btn-primary" data-testid="code-card-allow" @click="store">Allow and save</button>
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
  font-weight: 600;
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
