<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import ScopeChip from '@/components/settings/ScopeChip.vue'
import SchemaTree from '@/components/dev/SchemaTree.vue'
import { useHass } from '@/stores/hass'
import { useTokens } from '@/stores/tokens'
import { MCP_TOOLS, areasOf, deref, fetchOpenApi, flattenOperations, matchesQuery, type FlatOperation, type OpenApiDoc } from '@/dev/openapi'
import { SAMPLE_OPENAPI } from '@/dev/sampleOpenapi'
import { slotted, t as tr } from '@/i18n'
import { vRoving } from '@/composables/roving'

const hass = useHass()
const tokens = useTokens()
const router = useRouter()

type Tab = 'rest' | 'ws' | 'mcp'
const tab = ref<Tab>('rest')
const doc = ref<OpenApiDoc | null>(null)
const isSample = ref(false)
const loadError = ref<string | null>(null)
const loading = ref(false)

async function load() {
  loadError.value = null
  const s = await hass.freshHttpSession()
  if (!s) {
    doc.value = SAMPLE_OPENAPI
    isSample.value = true
    return
  }
  loading.value = true
  try {
    doc.value = await fetchOpenApi(s.baseUrl, s.token)
    isSample.value = false
  } catch (e) {
    loadError.value = e instanceof Error ? e.message : String(e)
    doc.value = null
  } finally {
    loading.value = false
  }
}
function useSample() {
  doc.value = SAMPLE_OPENAPI
  isSample.value = true
  loadError.value = null
}
onMounted(() => {
  load()
  if (tokens.supported === null) tokens.refresh()
})
watch(() => hass.mode, load)

// ---- REST explorer ----
const query = ref('')
const area = ref<string | null>(null)
const open = ref<Set<string>>(new Set())
const ops = computed(() => (doc.value ? flattenOperations(doc.value) : []))
const areas = computed(() => (doc.value ? areasOf(doc.value, ops.value) : []))
const visible = computed(() => ops.value.filter((o) => (!area.value || o.area === area.value) && matchesQuery(o, query.value)))
const grouped = computed(() => {
  const m = new Map<string, FlatOperation[]>()
  for (const o of visible.value) {
    if (!m.has(o.area)) m.set(o.area, [])
    m.get(o.area)!.push(o)
  }
  return [...m.entries()]
})
const keyOf = (o: FlatOperation) => `${o.method} ${o.path}`
function toggle(k: string) {
  const n = new Set(open.value)
  if (n.has(k)) n.delete(k)
  else n.add(k)
  open.value = n
}
const areaDesc = (name: string) => areas.value.find((a) => a.name === name)?.description ?? ''
const bodySchema = (o: FlatOperation) => o.requestBody?.content?.['application/json']?.schema
const responses = (o: FlatOperation) => Object.entries(o.responses ?? {})

// ---- WebSocket ----
const wsQuery = ref('')
const wsOpen = ref<Set<string>>(new Set())
const wsCommands = computed(() => (doc.value?.['x-runewatt-websocket'] ?? []).filter((c) => !wsQuery.value.trim() || `${c.name} ${c.summary ?? ''} ${c.scope}`.toLowerCase().includes(wsQuery.value.toLowerCase())))
function wsToggle(k: string) {
  const n = new Set(wsOpen.value)
  if (n.has(k)) n.delete(k)
  else n.add(k)
  wsOpen.value = n
}

// ---- MCP ----
const endpoint = computed(() => `${hass.httpSession()?.baseUrl ?? location.origin}/api/mcp`)
const clientConfig = computed(() =>
  JSON.stringify(
    {
      mcpServers: {
        runewatt: {
          type: 'http',
          url: endpoint.value,
          headers: { Authorization: 'Bearer runewatt_YOUR_TOKEN' },
        },
      },
    },
    null,
    2,
  ),
)
const curlExample = computed(
  () => `curl -s ${endpoint.value} \\
  -H 'Authorization: Bearer runewatt_YOUR_TOKEN' \\
  -H 'Content-Type: application/json' \\
  -H 'Accept: application/json, text/event-stream' \\
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call",
       "params":{"name":"list_api_areas","arguments":{}}}'`,
)
// The code in the WebSocket tab's opening sentence, by slot.
const WS_CODE: Record<string, string> = { path: '/api/websocket', auth: '{"type":"auth","access_token":"runewatt_…"}', id: 'id' }
const describeExample = `{"jsonrpc":"2.0","id":2,"method":"tools/call",
 "params":{"name":"describe_api","arguments":{"operation_id":"call_service"}}}`
const callExample = `{"jsonrpc":"2.0","id":3,"method":"tools/call",
 "params":{"name":"run_api","arguments":{
   "operation_id":"call_service",
   "path_params":{"domain":"light","service":"turn_on"},
   "body":{"entity_id":"light.kitchen","brightness_pct":60}}}}`
</script>

<template>
  <div class="dev">
    <header class="intro">
      <div class="intro-copy">
        <h2>{{ tr('dx.title') }}</h2>
        <p class="hint">{{ tr('dx.intro') }}</p>
      </div>
      <div class="tabs" role="tablist" v-roving :aria-label="tr('dx.reference')">
        <button type="button" role="tab" class="tab" :aria-selected="tab === 'rest'" @click="tab = 'rest'"><Icon name="code" :size="18" />{{ tr('dx.rest') }}</button>
        <button type="button" role="tab" class="tab" :aria-selected="tab === 'ws'" @click="tab = 'ws'"><Icon name="bolt" :size="18" />WebSocket</button>
        <button type="button" role="tab" class="tab" :aria-selected="tab === 'mcp'" @click="tab = 'mcp'"><Icon name="robot" :size="18" />{{ tr('dx.mcp') }}</button>
      </div>
    </header>

    <div v-if="loadError && tab !== 'mcp'" class="note bad" role="alert">
      <Icon name="alert" :size="20" />
      <div>
        <p>{{ loadError }}</p>
        <button class="btn btn-small" type="button" @click="useSample">{{ tr('dx.use_sample') }}</button>
      </div>
    </div>
    <p v-if="isSample && tab !== 'mcp'" class="note">
      <Icon name="sparkle" :size="18" />
      <span>{{ hass.mode === 'demo' ? tr('dx.demo_sample', { path: '/api/openapi.json' }) : tr('dx.sample') }}</span>
    </p>

    <!-- REST -->
    <section v-if="tab === 'rest' && doc" class="rest" :aria-label="tr('dx.rest')">
      <aside class="areas" :aria-label="tr('dx.areas')">
        <label class="search">
          <Icon name="search" :size="18" />
          <input v-model="query" type="search" :placeholder="tr('dx.search_ph')" :aria-label="tr('dx.search_ops')" />
        </label>
        <button type="button" class="area" :aria-pressed="area === null" @click="area = null">
          <span>{{ tr('dx.all_areas') }}</span><span class="count">{{ ops.length }}</span>
        </button>
        <button v-for="a in areas" :key="a.name" type="button" class="area" :aria-pressed="area === a.name" :title="a.description" @click="area = area === a.name ? null : a.name">
          <span>{{ a.name }}</span><span class="count">{{ a.count }}</span>
        </button>
        <a class="raw" :href="isSample ? undefined : `${hass.httpSession()?.baseUrl}/api/openapi.json`" :aria-disabled="isSample" target="_blank" rel="noopener">
          <Icon name="external" :size="16" />openapi.json
        </a>
      </aside>

      <div class="ops">
        <p v-if="!grouped.length" class="hint">{{ tr('dx.no_match', { query }) }}</p>
        <section v-for="[name, list] in grouped" :key="name" class="group" :aria-labelledby="`area-${name}`">
          <header class="group-head">
            <h3 :id="`area-${name}`">{{ name }}</h3>
            <p class="hint">{{ areaDesc(name) }}</p>
          </header>
          <ul class="op-list">
            <li v-for="o in list" :key="keyOf(o)" class="op" :class="{ open: open.has(keyOf(o)) }">
              <button type="button" class="op-row" :aria-expanded="open.has(keyOf(o))" @click="toggle(keyOf(o))">
                <span class="method" :data-m="o.method">{{ o.method.toUpperCase() }}</span>
                <code class="path">{{ o.path }}</code>
                <span class="summary">{{ o.summary }}</span>
                <ScopeChip v-if="o['x-runewatt-scope']" :scope="o['x-runewatt-scope']" :catalog="tokens.scopes" raw />
                <Icon name="chevron" :size="16" class="chev" />
              </button>
              <div v-if="open.has(keyOf(o))" class="op-detail">
                <p v-if="o.description" class="desc">{{ o.description }}</p>
                <dl class="meta">
                  <dt>{{ tr('dx.op_id') }}</dt>
                  <dd><code>{{ o.operationId }}</code></dd>
                  <dt>{{ tr('dx.permission') }}</dt>
                  <dd><code>{{ o['x-runewatt-scope'] ?? tr('dx.undeclared') }}</code></dd>
                </dl>
                <div v-if="o.parameters?.length" class="part">
                  <h4>{{ tr('dx.params') }}</h4>
                  <table class="params">
                    <thead>
                      <tr>
                        <th scope="col">{{ tr('nd.name') }}</th>
                        <th scope="col">{{ tr('dx.in') }}</th>
                        <th scope="col">{{ tr('dx.type') }}</th>
                        <th scope="col">{{ tr('dx.description') }}</th>
                      </tr>
                    </thead>
                    <tbody>
                      <tr v-for="p in o.parameters" :key="p.name + p.in">
                        <td><code>{{ p.name }}</code><span v-if="p.required" class="req">{{ tr('dx.required') }}</span></td>
                        <td>{{ p.in }}</td>
                        <td><code>{{ deref(doc, p.schema)?.type ?? 'string' }}</code></td>
                        <td>{{ p.description }}</td>
                      </tr>
                    </tbody>
                  </table>
                </div>
                <div v-if="bodySchema(o)" class="part">
                  <h4>{{ tr('dx.body') }}</h4>
                  <SchemaTree :doc="doc" :schema="bodySchema(o)" />
                </div>
                <div v-if="responses(o).length" class="part">
                  <h4>{{ tr('dx.responses') }}</h4>
                  <div v-for="[code, r] in responses(o)" :key="code" class="resp">
                    <p><span class="code" :data-ok="code.startsWith('2')">{{ code }}</span>{{ r.description }}</p>
                    <SchemaTree v-if="r.content?.['application/json']?.schema" :doc="doc" :schema="r.content['application/json'].schema" />
                  </div>
                </div>
              </div>
            </li>
          </ul>
        </section>
      </div>
    </section>

    <!-- WebSocket -->
    <section v-if="tab === 'ws' && doc" class="ws" :aria-label="tr('dx.ws_commands')">
      <p class="hint">
        <template v-for="(part, i) in slotted(tr('dx.ws_hint'))" :key="i"
          ><code v-if="part.slot">{{ WS_CODE[part.slot] }}</code><template v-else>{{ part.text }}</template></template
        >
      </p>
      <label class="search wide">
        <Icon name="search" :size="18" />
        <input v-model="wsQuery" type="search" :placeholder="tr('dx.search_cmds')" :aria-label="tr('dx.search_cmds')" />
      </label>
      <ul class="op-list">
        <li v-for="c in wsCommands" :key="c.name" class="op" :class="{ open: wsOpen.has(c.name) }">
          <button type="button" class="op-row" :aria-expanded="wsOpen.has(c.name)" @click="wsToggle(c.name)">
            <span class="method" :data-m="c.subscription ? 'sub' : 'cmd'">{{ c.subscription ? 'SUB' : 'CMD' }}</span>
            <code class="path">{{ c.name }}</code>
            <span class="summary">{{ c.summary }}</span>
            <ScopeChip :scope="c.scope" :catalog="tokens.scopes" raw />
            <Icon name="chevron" :size="16" class="chev" />
          </button>
          <div v-if="wsOpen.has(c.name)" class="op-detail">
            <div class="part">
              <h4>{{ tr('dx.message') }}</h4>
              <pre><code>{{ JSON.stringify({ id: 7, type: c.name, ...(c.params ? { '…': tr('dx.params_below') } : {}) }) }}</code></pre>
            </div>
            <div v-if="c.params" class="part">
              <h4>{{ tr('dx.params') }}</h4>
              <SchemaTree :doc="doc" :schema="c.params" />
            </div>
            <div v-if="c.result" class="part">
              <h4>{{ tr('dx.result') }}</h4>
              <SchemaTree :doc="doc" :schema="c.result" />
            </div>
            <p v-if="c.subscription" class="hint">
              <template v-for="(part, i) in slotted(tr('dx.sub_hint'))" :key="i"
                ><code v-if="part.slot">{"type":"event"}</code><template v-else>{{ part.text }}</template></template
              >
            </p>
          </div>
        </li>
      </ul>
    </section>

    <!-- MCP -->
    <section v-if="tab === 'mcp'" class="mcp" :aria-label="tr('dx.mcp')">
      <div class="mcp-hero">
        <div class="mcp-copy">
          <h3>{{ tr('dx.hero') }}</h3>
          <p>{{ tr('dx.hero_text', { count: MCP_TOOLS.length }) }}</p>
          <button class="btn btn-primary" type="button" @click="router.push('/settings/tokens?preset=mcp')"><Icon name="key" :size="18" />{{ tr('dx.create_token') }}</button>
        </div>
        <div class="endpoint">
          <span class="label">{{ tr('dx.endpoint') }}</span>
          <code>{{ endpoint }}</code>
          <CopyButton :text="endpoint" :label="tr('dx.copy_url')" small />
          <p class="hint">
            <template v-for="(part, i) in slotted(tr('dx.transport'))" :key="i"
              ><code v-if="part.slot">mcp</code><template v-else>{{ part.text }}</template></template
            >
          </p>
        </div>
      </div>

      <section aria-labelledby="flow-h">
        <h3 id="flow-h">{{ tr('dx.flow') }}</h3>
        <ol class="flow">
          <li><code>list_api_areas</code><span>{{ tr('dx.flow1') }}</span></li>
          <li><code>describe_api</code><span>{{ tr('dx.flow2') }}</span></li>
          <li>
            <code>read_api</code> / <code>run_api</code
            ><span
              ><template v-for="(part, i) in slotted(tr('dx.flow3'))" :key="i"
                ><code v-if="part.slot">{{ part.slot }}</code><template v-else>{{ part.text }}</template></template
              ></span
            >
          </li>
        </ol>
      </section>

      <section aria-labelledby="tools-h">
        <h3 id="tools-h">{{ tr('dx.tools', { count: MCP_TOOLS.length }) }}</h3>
        <dl class="tools">
          <template v-for="t in MCP_TOOLS" :key="t.name">
            <dt><code>{{ t.name }}</code></dt>
            <dd>
              <p>{{ t.summary }}</p>
              <code class="sig">{{ t.input }}</code>
            </dd>
          </template>
        </dl>
      </section>

      <div class="snips">
        <section class="snip" aria-labelledby="cfg-h">
          <header>
            <h3 id="cfg-h">{{ tr('dx.cfg') }}</h3>
            <CopyButton :text="clientConfig" small />
          </header>
          <p class="hint">{{ tr('dx.cfg_hint') }}</p>
          <pre><code>{{ clientConfig }}</code></pre>
        </section>
        <section class="snip" aria-labelledby="curl-h">
          <header>
            <h3 id="curl-h">{{ tr('dx.curl') }}</h3>
            <CopyButton :text="curlExample" small />
          </header>
          <p class="hint">{{ tr('dx.curl_hint') }}</p>
          <pre><code>{{ curlExample }}</code></pre>
          <pre><code>{{ describeExample }}</code></pre>
          <pre><code>{{ callExample }}</code></pre>
        </section>
      </div>
    </section>

    <p v-if="loading" class="hint">{{ tr('dx.loading') }}</p>
  </div>
</template>

<style scoped>
.dev {
  display: grid;
  gap: 22px;
}
.intro {
  display: grid;
  gap: 16px;
}
.intro-copy {
  display: grid;
  gap: 6px;
}
h2 {
  font-size: var(--t-xl);
}
/* The page title, the same size as other settings pages' titles. */
.intro-copy h2 {
  font-size: var(--t-2xl, 1.6rem);
}
h3 {
  font-size: var(--t-l);
}
h4 {
  font-family: var(--font-body);
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  margin: 0 0 6px;
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
  max-width: 70ch;
}
code,
pre {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
}
code {
  font-size: 0.9em;
}
.tabs {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
}
.tab {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-height: 40px;
  padding: 0 16px;
  border-radius: var(--radius-pill);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  color: var(--ink-muted);
  border: 1.5px solid var(--line);
  transition:
    color 160ms,
    background-color 160ms,
    border-color 160ms;
}
.tab:hover {
  color: var(--ink);
}
.tab[aria-selected='true'] {
  color: var(--selection-ink);
  background: var(--selection);
  border-color: var(--selection);
}
.note {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.note.bad {
  color: var(--ink);
  padding: 14px;
  border-radius: var(--radius-m);
  background: var(--danger-soft);
}
.note.bad > div {
  display: grid;
  gap: 8px;
  justify-items: start;
}

/* REST */
.rest {
  display: grid;
  grid-template-columns: 220px minmax(0, 1fr);
  gap: 28px;
  align-items: start;
}
.areas {
  position: sticky;
  top: 20px;
  display: grid;
  gap: 2px;
}
.search {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 12px;
  min-height: 42px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1.5px solid var(--line);
  margin-bottom: 10px;
  color: var(--ink-muted);
}
.search:focus-within {
  border-color: var(--accent);
}
.search input {
  border: 0;
  background: transparent;
  outline: none;
  width: 100%;
  color: var(--ink);
}
.search.wide {
  max-width: 420px;
}
.area {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
  min-height: 36px;
  padding: 0 12px;
  border-radius: var(--radius-s);
  font-weight: var(--weight-strong);
  text-align: left;
  color: var(--ink-muted);
}
.area:hover {
  background: var(--surface);
  color: var(--ink);
}
.area[aria-pressed='true'] {
  background: var(--surface-2);
  color: var(--ink);
}
.count {
  font-family: var(--font-num, var(--font-display));
  font-variant-numeric: tabular-nums;
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.raw {
  display: inline-flex;
  gap: 6px;
  align-items: center;
  margin-top: 12px;
  padding: 0 12px;
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
}
.raw[aria-disabled='true'] {
  color: var(--ink-muted);
  pointer-events: none;
}
.ops {
  display: grid;
  gap: 30px;
}
.group {
  display: grid;
  gap: 10px;
}
.group-head {
  display: flex;
  align-items: baseline;
  gap: 12px;
  flex-wrap: wrap;
}
.group-head h3 {
  font-stretch: 90%;
}
.op-list {
  list-style: none;
  margin: 0;
  padding: 0;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  box-shadow: var(--elev-1);
  outline: var(--outline-w) solid var(--line);
  overflow: hidden;
}
.op + .op {
  border-top: 1px solid var(--line);
}
.op-row {
  width: 100%;
  display: grid;
  grid-template-columns: 64px minmax(0, auto) minmax(0, 1fr) auto 16px;
  align-items: center;
  gap: 14px;
  padding: 12px 16px;
  text-align: left;
}
.op-row:hover {
  background: color-mix(in oklab, var(--surface-2) 60%, transparent);
}
.method {
  justify-self: start;
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: 0.74rem;
  font-weight: 800;
  letter-spacing: 0.02em;
  padding: 3px 8px;
  border-radius: 6px;
  --m: var(--state-cool);
  color: color-mix(in oklab, var(--m) 72%, var(--ink));
  background: color-mix(in oklab, var(--m) 16%, var(--surface));
}
.method[data-m='post'],
.method[data-m='cmd'] {
  --m: var(--state-locked);
}
.method[data-m='put'],
.method[data-m='patch'] {
  --m: var(--state-open);
}
.method[data-m='delete'] {
  --m: var(--state-alarm);
}
.method[data-m='sub'] {
  --m: var(--state-motion);
}
.path {
  font-weight: var(--weight-strong);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.summary {
  color: var(--ink-muted);
  font-size: var(--t-s);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.chev {
  color: var(--ink-muted);
  transition: transform 200ms var(--ease-out);
}
.op.open .chev {
  transform: rotate(90deg);
}
.op-detail {
  padding: 4px 18px 18px 94px;
  display: grid;
  gap: 16px;
}
.desc {
  max-width: 70ch;
}
.meta {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 4px 14px;
  margin: 0;
  font-size: var(--t-s);
}
.meta dt {
  color: var(--ink-muted);
}
.meta dd {
  margin: 0;
}
.params {
  width: 100%;
  border-collapse: collapse;
  font-size: var(--t-s);
}
.params th {
  text-align: left;
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  padding: 4px 10px 6px 0;
  border-bottom: 1px solid var(--line);
}
.params td {
  padding: 6px 10px 6px 0;
  vertical-align: top;
  border-bottom: 1px solid color-mix(in oklab, var(--line) 50%, transparent);
}
.req {
  margin-left: 6px;
  font-size: var(--t-xs);
  color: var(--danger);
  font-weight: var(--weight-strong);
}
.resp {
  display: grid;
  gap: 6px;
  margin-bottom: 10px;
}
.resp p {
  display: flex;
  gap: 10px;
  align-items: center;
  font-size: var(--t-s);
}
.code {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-weight: 800;
  font-size: var(--t-xs);
  padding: 1px 7px;
  border-radius: 6px;
  background: var(--danger-soft);
}
.code[data-ok='true'] {
  background: color-mix(in oklab, var(--state-locked) 18%, var(--surface));
}
pre {
  margin: 0;
  padding: 12px 14px;
  border-radius: var(--radius-s);
  background: var(--surface-2);
  font-size: 0.82rem;
  line-height: 1.55;
  overflow-x: auto;
  white-space: pre;
}

/* WebSocket */
.ws {
  display: grid;
  gap: 14px;
}

/* MCP */
.mcp {
  display: grid;
  gap: 34px;
}
.mcp-hero {
  display: grid;
  grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr);
  gap: 18px;
}
.mcp-copy {
  display: grid;
  gap: 12px;
  align-content: start;
  justify-items: start;
  padding: 24px;
  border-radius: var(--radius-l);
  color: var(--accent-ink);
  background:
    radial-gradient(140% 120% at 100% 0%, color-mix(in oklab, var(--accent) 70%, var(--ink)) 0%, transparent 55%),
    var(--accent);
  box-shadow: var(--elev-2);
}
.mcp-copy h3 {
  font-size: var(--t-2xl);
  font-stretch: 85%;
}
.mcp-copy p {
  max-width: 52ch;
}
.mcp-copy .btn-primary {
  background: var(--accent-ink);
  color: var(--accent);
  margin-top: 6px;
}
.endpoint {
  display: grid;
  gap: 10px;
  align-content: start;
  justify-items: start;
  padding: 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  box-shadow: var(--elev-1);
  outline: var(--outline-w) solid var(--line);
}
.endpoint .label {
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.endpoint > code {
  font-size: 1rem;
  font-weight: var(--weight-strong);
  word-break: break-all;
}
.flow {
  list-style: none;
  counter-reset: step;
  margin: 12px 0 0;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 12px;
}
.flow li {
  counter-increment: step;
  display: grid;
  gap: 6px;
  align-content: start;
  padding: 16px 16px 16px 56px;
  position: relative;
  border-radius: var(--radius-m);
  background: var(--surface);
  outline: var(--outline-w) solid var(--line);
}
.flow li::before {
  content: counter(step);
  position: absolute;
  left: 16px;
  top: 14px;
  width: 28px;
  height: 28px;
  border-radius: var(--radius-dot);
  display: grid;
  place-items: center;
  font-family: var(--font-display);
  font-weight: var(--weight-strong);
  background: var(--chosen);
  color: var(--chosen-ink);
}
.flow code {
  font-weight: var(--weight-strong);
}
.flow span {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.tools {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 14px 24px;
  margin: 12px 0 0;
}
.tools dt code {
  font-weight: var(--weight-strong);
  font-size: 0.95rem;
}
.tools dd {
  margin: 0;
  display: grid;
  gap: 4px;
}
.sig {
  font-size: 0.8rem;
  color: var(--ink-muted);
}
.snips {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(380px, 1fr));
  gap: 18px;
}
.snip {
  display: grid;
  gap: 10px;
  align-content: start;
}
.snip header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}
@media (max-width: 900px) {
  .rest,
  .mcp-hero,
  .flow {
    grid-template-columns: 1fr;
  }
  .areas {
    position: static;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .search {
    flex-basis: 100%;
  }
  .op-row {
    grid-template-columns: 56px minmax(0, 1fr) 16px;
  }
  .op-row .summary,
  .op-row :deep(.chip) {
    display: none;
  }
  .op-detail {
    padding-left: 18px;
  }
  .tools {
    grid-template-columns: 1fr;
  }
}
</style>
