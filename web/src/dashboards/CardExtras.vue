<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { domainOf, entityName } from '@/utils/entity'
import type { AlarmMode, Card, CardAction, Condition, TapAction } from './types'
import { ALARM_MODES, MAX_CONDITIONS, MAX_MARKDOWN_LEN, TAP_TOGGLE_DOMAINS, TAP_TYPES, describeConditions, isSensitiveService, parseTemplate } from './model'
import { useDashboards } from './store'

// Editor controls for the newer card options, tap/hold actions and visibility rules. The
// parent's validation (validateDashboard) shows any error under the form.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const store = useDashboards()
const opt = computed(() => (props.card.options ??= {}))

const markdownError = computed(() => {
  if (props.card.type !== 'markdown') return ''
  try {
    parseTemplate(props.card.options?.text ?? '', MAX_MARKDOWN_LEN)
    return ''
  } catch (e) {
    return (e as Error).message
  }
})

function setOpt<K extends keyof NonNullable<Card['options']>>(k: K, v: NonNullable<Card['options']>[K] | undefined | '') {
  if (v === undefined || v === '' || (typeof v === 'number' && Number.isNaN(v))) delete opt.value[k]
  else opt.value[k] = v as never
}
function toggleMode(m: AlarmMode) {
  const cur = new Set(opt.value.modes ?? ['home', 'away'])
  if (cur.has(m)) cur.delete(m)
  else cur.add(m)
  const list = ALARM_MODES.filter((x) => cur.has(x))
  if (list.length) opt.value.modes = list
}

// ---- tap / hold ----
const takesTap = computed(() => TAP_TYPES.includes(props.card.type))
const canToggle = computed(() => !!props.card.entity && TAP_TOGGLE_DOMAINS.includes(domainOf(props.card.entity)))
const services = computed(() => Object.entries(hass.services).flatMap(([d, svcs]) => Object.keys(svcs).map((s) => `${d}.${s}`)).sort())
const dashboards = computed(() => store.list.map((d) => ({ id: d.dashboard_id, title: d.title })))

function kindOf(k: 'tap_action' | 'hold_action'): string {
  return props.card[k]?.action ?? 'default'
}
function setKind(k: 'tap_action' | 'hold_action', kind: string) {
  const c = props.card
  const firstEntity = c.entity ?? hass.entityList.find((e) => domainOf(e.entity_id) === 'light')?.entity_id ?? 'light.x'
  const next: Record<string, TapAction | undefined> = {
    default: undefined,
    none: { action: 'none' },
    'more-info': { action: 'more-info' },
    toggle: { action: 'toggle' },
    navigate: { action: 'navigate', dashboard: dashboards.value.find((d) => d.id !== store.current?.id)?.id ?? 'home' },
    call: { action: 'call', call: { label: 'Run', service: `${domainOf(firstEntity)}.toggle`, target: { entity_id: [firstEntity] } } },
  }
  if (next[kind]) c[k] = next[kind]
  else delete c[k]
}
function callOf(k: 'tap_action' | 'hold_action'): CardAction | null {
  const t = props.card[k]
  return t?.action === 'call' ? t.call : null
}
function navOf(k: 'tap_action' | 'hold_action'): { dashboard: string } | null {
  const t = props.card[k]
  return t?.action === 'navigate' ? t : null
}
function setService(a: CardAction, s: string) {
  a.service = s
  if (isSensitiveService(s)) a.confirm = true
}
function setTargets(a: CardAction, ev: Event) {
  a.target.entity_id = [...(ev.target as HTMLSelectElement).selectedOptions].map((o) => o.value).slice(0, 24)
}

// ---- visibility ----
type Kind = 'state' | 'numeric' | 'screen' | 'time' | 'any'
const conds = computed(() => props.card.visible ?? [])
const kindOfCond = (c: Condition): Kind => (['state', 'numeric', 'screen', 'time', 'any'] as const).find((k) => k in c)!
function addCond(kind: Kind) {
  const first = props.card.entity ?? hass.entityList[0]?.entity_id ?? 'light.x'
  const c: Condition =
    kind === 'state'
      ? { state: first, is: [hass.entities[first]?.state ?? 'on'] }
      : kind === 'numeric'
        ? { numeric: hass.entityList.find((e) => domainOf(e.entity_id) === 'sensor')?.entity_id ?? first, above: 0 }
        : kind === 'screen'
          ? { screen: ['tablet', 'desktop'] }
          : { time: { after: '07:00', before: '22:00' } }
  props.card.visible = [...conds.value, c].slice(0, MAX_CONDITIONS)
}
function removeCond(i: number) {
  const list = conds.value.filter((_, j) => j !== i)
  if (list.length) props.card.visible = list
  else delete props.card.visible
}
const splitStates = (s: string) =>
  s
    .split(',')
    .map((x) => x.trim())
    .filter(Boolean)
    .slice(0, 8)
function setStates(c: Condition, key: 'is' | 'not', v: string) {
  const list = splitStates(v)
  const o = c as { is?: string[]; not?: string[] }
  if (list.length) o[key] = list
  else delete o[key]
}
function setNum(c: Condition, key: 'above' | 'below', v: string) {
  const o = c as { above?: number; below?: number }
  if (v === '' || !Number.isFinite(Number(v))) delete o[key]
  else o[key] = Number(v)
}
function setTime(c: Condition, key: 'after' | 'before', v: string) {
  const t = (c as { time: { after?: string; before?: string } }).time
  if (v) t[key] = v
  else delete t[key]
}
function toggleScreen(c: Condition, s: 'phone' | 'tablet' | 'desktop') {
  const o = c as { screen: ('phone' | 'tablet' | 'desktop')[] }
  const set = new Set(o.screen)
  if (set.has(s)) set.delete(s)
  else set.add(s)
  const next = (['phone', 'tablet', 'desktop'] as const).filter((x) => set.has(x))
  if (next.length) o.screen = next
}
</script>

<template>
  <div class="extras">
    <!-- per-type options -->
    <label v-if="card.type === 'chart'" class="field">
      <span>Style</span>
      <select :value="opt.style ?? 'line'" class="input" @change="(e) => setOpt('style', (e.target as HTMLSelectElement).value as 'line')">
        <option value="line">Lines</option>
        <option value="area">Filled area</option>
        <option value="bar">Bars (hourly average)</option>
      </select>
    </label>

    <div v-if="card.type === 'list'" class="row2">
      <label class="field">
        <span>Show</span>
        <select :value="opt.filter ?? ''" class="input" @change="(e) => setOpt('filter', (e.target as HTMLSelectElement).value as 'active')">
          <option value="">Every device</option>
          <option value="active">Only the ones on or open</option>
          <option value="inactive">Only the ones off or closed</option>
          <option value="unavailable">Only unavailable ones</option>
        </select>
      </label>
      <label class="field">
        <span>When nothing matches</span>
        <input :value="opt.empty ?? ''" class="input" maxlength="60" placeholder="Nothing to show" @input="(e) => setOpt('empty', (e.target as HTMLInputElement).value)" />
      </label>
    </div>

    <div v-if="card.type === 'glance'" class="row3">
      <label class="field">
        <span>Columns</span>
        <select :value="opt.columns ?? ''" class="input" @change="(e) => setOpt('columns', Number((e.target as HTMLSelectElement).value) || undefined)">
          <option value="">Automatic</option>
          <option v-for="n in [2, 3, 4, 5, 6, 7, 8]" :key="n" :value="n">{{ n }}</option>
        </select>
      </label>
      <label class="check"><input type="checkbox" :checked="opt.show_name !== false" @change="(e) => setOpt('show_name', (e.target as HTMLInputElement).checked ? undefined : false)" /> Names</label>
      <label class="check"><input type="checkbox" :checked="opt.show_state !== false" @change="(e) => setOpt('show_state', (e.target as HTMLInputElement).checked ? undefined : false)" /> States</label>
    </div>

    <div v-if="card.type === 'button'" class="row2">
      <label class="field">
        <span>Icon</span>
        <input :value="opt.icon ?? ''" class="input" maxlength="32" placeholder="From the device" @input="(e) => setOpt('icon', (e.target as HTMLInputElement).value.trim())" />
      </label>
      <label class="check"><input type="checkbox" :checked="opt.show_state !== false" @change="(e) => setOpt('show_state', (e.target as HTMLInputElement).checked ? undefined : false)" /> Show the state</label>
    </div>

    <label v-if="card.type === 'area'" class="field">
      <span>Room</span>
      <select :value="opt.area ?? ''" class="input" @change="(e) => setOpt('area', (e.target as HTMLSelectElement).value)">
        <option value="" disabled>Pick a room</option>
        <option v-for="a in hass.areas" :key="a.area_id" :value="a.area_id">{{ a.name }}</option>
      </select>
    </label>

    <div v-if="card.type === 'weather'" class="row2">
      <label class="field">
        <span>Forecast</span>
        <select :value="opt.forecast ?? 'daily'" class="input" @change="(e) => setOpt('forecast', (e.target as HTMLSelectElement).value as 'daily')">
          <option value="daily">Daily</option>
          <option value="hourly">Hourly</option>
          <option value="none">None</option>
        </select>
      </label>
      <label class="field">
        <span>How many</span>
        <select :value="opt.days ?? 5" class="input" @change="(e) => setOpt('days', Number((e.target as HTMLSelectElement).value))">
          <option v-for="n in 7" :key="n" :value="n">{{ n }}</option>
        </select>
      </label>
    </div>

    <template v-if="card.type === 'markdown'">
      <label class="field">
        <span>Text</span>
        <textarea :value="opt.text ?? ''" class="input area" rows="6" :maxlength="MAX_MARKDOWN_LEN" spellcheck="true" @input="(e) => setOpt('text', (e.target as HTMLTextAreaElement).value)"></textarea>
      </label>
      <p class="hint">
        <code>#</code> headings, <code>-</code> or <code>1.</code> lists, <code>&gt;</code> quotes, <code>---</code> rules, <code>**bold**</code>, <code>*italic*</code>,
        <code>`code`</code>, and live values like <code v-pre>{{ state(sensor.id) | round(1) }}</code>. Links and HTML are shown as plain text.
      </p>
      <p v-if="markdownError" class="err" role="alert">{{ markdownError }}</p>
    </template>

    <div v-if="card.type === 'logbook'" class="row2">
      <label class="field">
        <span>Look back</span>
        <select :value="opt.hours ?? 24" class="input" @change="(e) => setOpt('hours', Number((e.target as HTMLSelectElement).value))">
          <option :value="6">6 hours</option>
          <option :value="24">24 hours</option>
          <option :value="72">3 days</option>
          <option :value="168">A week</option>
        </select>
      </label>
      <label class="field">
        <span>At most</span>
        <select :value="opt.limit ?? 12" class="input" @change="(e) => setOpt('limit', Number((e.target as HTMLSelectElement).value))">
          <option v-for="n in [5, 8, 12, 20, 30, 50]" :key="n" :value="n">{{ n }} entries</option>
        </select>
      </label>
    </div>

    <template v-if="card.type === 'statistic'">
      <div class="row2">
        <label class="field">
          <span>Show</span>
          <select :value="opt.stat ?? 'mean'" class="input" @change="(e) => setOpt('stat', (e.target as HTMLSelectElement).value as 'mean')">
            <option value="mean">Average</option>
            <option value="min">Lowest</option>
            <option value="max">Highest</option>
            <option value="change">Change</option>
            <option value="current">Current value</option>
          </select>
        </label>
        <label class="field">
          <span>Over</span>
          <select :value="opt.hours ?? 24" class="input" @change="(e) => setOpt('hours', Number((e.target as HTMLSelectElement).value))">
            <option :value="1">1 hour</option>
            <option :value="6">6 hours</option>
            <option :value="24">24 hours</option>
            <option :value="168">A week</option>
          </select>
        </label>
      </div>
      <label class="check"><input type="checkbox" :checked="!!opt.graph" @change="(e) => setOpt('graph', (e.target as HTMLInputElement).checked || undefined)" /> Show a small graph</label>
    </template>

    <div v-if="card.type === 'alarm-panel'" class="field">
      <span>Arming buttons</span>
      <div class="chips">
        <label v-for="m in ALARM_MODES" :key="m" class="check">
          <input type="checkbox" :checked="(opt.modes ?? ['home', 'away']).includes(m)" @change="toggleMode(m)" /> <span class="cap">{{ m }}</span>
        </label>
      </div>
      <p class="hint">Every arm and disarm asks for confirmation first.</p>
    </div>

    <template v-if="card.type === 'clock'">
      <div class="row2">
        <label class="field">
          <span>Face</span>
          <select :value="opt.style ?? 'digital'" class="input" @change="(e) => setOpt('style', (e.target as HTMLSelectElement).value as 'digital')">
            <option value="digital">Digital</option>
            <option value="analog">Analog</option>
          </select>
        </label>
        <label class="field">
          <span>Time zone</span>
          <input :value="opt.time_zone ?? ''" class="input" maxlength="40" placeholder="This home’s" @input="(e) => setOpt('time_zone', (e.target as HTMLInputElement).value.trim())" />
        </label>
      </div>
      <div class="chips">
        <label class="check"><input type="checkbox" :checked="!!opt.seconds" @change="(e) => setOpt('seconds', (e.target as HTMLInputElement).checked || undefined)" /> Seconds</label>
        <label class="check"><input type="checkbox" :checked="opt.date !== false" @change="(e) => setOpt('date', (e.target as HTMLInputElement).checked ? undefined : false)" /> Date</label>
      </div>
    </template>

    <!-- tap and hold -->
    <details v-if="takesTap" class="look" :open="!!(card.tap_action || card.hold_action)">
      <summary>When tapped or held</summary>
      <div v-for="k in ['tap_action', 'hold_action'] as const" :key="k" class="tap">
        <label class="field">
          <span>{{ k === 'tap_action' ? 'Tap' : 'Press and hold' }}</span>
          <select :value="kindOf(k)" class="input" @change="(e) => setKind(k, (e.target as HTMLSelectElement).value)">
            <option value="default">{{ k === 'tap_action' ? 'Default for this card' : 'Nothing' }}</option>
            <option value="none">Nothing</option>
            <option value="more-info">Show details</option>
            <option v-if="canToggle" value="toggle">{{ card.entity && ['scene', 'script'].includes(domainOf(card.entity)) ? 'Activate' : 'Toggle' }}</option>
            <option value="navigate">Open a dashboard</option>
            <option value="call">Run an action</option>
          </select>
        </label>
        <label v-if="card[k]?.action === 'navigate'" class="field">
          <span>Dashboard</span>
          <select :value="navOf(k)?.dashboard" class="input" @change="(e) => (navOf(k)!.dashboard = (e.target as HTMLSelectElement).value)">
            <option v-for="d in dashboards" :key="d.id" :value="d.id">{{ d.title }}</option>
          </select>
        </label>
        <div v-if="callOf(k)" class="action">
          <input v-model="callOf(k)!.label" class="input" maxlength="40" aria-label="Action name" />
          <select :value="callOf(k)!.service" class="input" aria-label="Service" @change="(e) => setService(callOf(k)!, (e.target as HTMLSelectElement).value)">
            <option v-if="!services.includes(callOf(k)!.service)" :value="callOf(k)!.service">{{ callOf(k)!.service }}</option>
            <option v-for="s in services" :key="s" :value="s">{{ s }}{{ isSensitiveService(s) ? ' (asks first)' : '' }}</option>
          </select>
          <select multiple class="input targets" aria-label="Devices it acts on" @change="(e) => setTargets(callOf(k)!, e)">
            <option
              v-for="e in hass.entityList.filter((x) => domainOf(x.entity_id) === callOf(k)!.service.split('.')[0] || callOf(k)!.service.startsWith('homeassistant.'))"
              :key="e.entity_id"
              :value="e.entity_id"
              :selected="callOf(k)!.target.entity_id.includes(e.entity_id)"
            >
              {{ entityName(e) }}
            </option>
          </select>
          <label class="check">
            <input v-model="callOf(k)!.confirm" type="checkbox" :disabled="isSensitiveService(callOf(k)!.service)" />
            Ask before running{{ isSensitiveService(callOf(k)!.service) ? ' (required for this action)' : '' }}
          </label>
        </div>
      </div>
    </details>

    <!-- visibility -->
    <details class="look" :open="conds.length > 0">
      <summary>Show only when…</summary>
      <p class="hint">Every rule must hold. Editors still see hidden cards, dimmed.</p>
      <div v-for="(c, i) in conds" :key="i" class="cond">
        <template v-if="kindOfCond(c) === 'state' && 'state' in c">
          <select v-model="c.state" class="input" aria-label="Device">
            <option v-for="e in hass.entityList" :key="e.entity_id" :value="e.entity_id">{{ entityName(e) }}</option>
          </select>
          <input :value="(c.is ?? []).join(', ')" class="input" placeholder="is (e.g. on, open)" aria-label="State is one of" @change="(e) => setStates(c, 'is', (e.target as HTMLInputElement).value)" />
          <input :value="(c.not ?? []).join(', ')" class="input" placeholder="is not" aria-label="State is not" @change="(e) => setStates(c, 'not', (e.target as HTMLInputElement).value)" />
        </template>
        <template v-else-if="kindOfCond(c) === 'numeric' && 'numeric' in c">
          <select v-model="c.numeric" class="input" aria-label="Sensor">
            <option v-for="e in hass.entityList.filter((x) => ['sensor', 'number', 'input_number'].includes(domainOf(x.entity_id)))" :key="e.entity_id" :value="e.entity_id">
              {{ entityName(e) }}
            </option>
          </select>
          <input :value="c.above ?? ''" class="input" type="number" placeholder="above" aria-label="Above" @change="(e) => setNum(c, 'above', (e.target as HTMLInputElement).value)" />
          <input :value="c.below ?? ''" class="input" type="number" placeholder="below" aria-label="Below" @change="(e) => setNum(c, 'below', (e.target as HTMLInputElement).value)" />
        </template>
        <template v-else-if="kindOfCond(c) === 'screen' && 'screen' in c">
          <span class="lbl">On</span>
          <label v-for="s in ['phone', 'tablet', 'desktop'] as const" :key="s" class="check">
            <input type="checkbox" :checked="c.screen.includes(s)" @change="toggleScreen(c, s)" /> <span class="cap">{{ s }}</span>
          </label>
        </template>
        <template v-else-if="kindOfCond(c) === 'time' && 'time' in c">
          <span class="lbl">Between</span>
          <input :value="c.time.after ?? ''" class="input" type="time" aria-label="After" @change="(e) => setTime(c, 'after', (e.target as HTMLInputElement).value)" />
          <input :value="c.time.before ?? ''" class="input" type="time" aria-label="Before" @change="(e) => setTime(c, 'before', (e.target as HTMLInputElement).value)" />
        </template>
        <span v-else class="lbl">{{ describeConditions([c]) }}</span>
        <button class="icon-btn" type="button" aria-label="Remove rule" @click="removeCond(i)"><Icon name="trash" :size="15" /></button>
      </div>
      <div v-if="conds.length < MAX_CONDITIONS" class="chips">
        <button class="btn btn-small" type="button" @click="addCond('state')"><Icon name="plus" :size="14" /> A device’s state</button>
        <button class="btn btn-small" type="button" @click="addCond('numeric')"><Icon name="plus" :size="14" /> A number</button>
        <button class="btn btn-small" type="button" @click="addCond('screen')"><Icon name="plus" :size="14" /> Screen size</button>
        <button class="btn btn-small" type="button" @click="addCond('time')"><Icon name="plus" :size="14" /> Time of day</button>
      </div>
    </details>
  </div>
</template>

<style scoped>
.extras {
  display: grid;
  gap: 14px;
}
.row2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
  align-items: end;
}
.row3 {
  display: grid;
  grid-template-columns: 1fr auto auto;
  gap: 10px;
  align-items: end;
}
.check {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 40px;
  font-size: var(--t-s);
}
.cap {
  text-transform: capitalize;
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 8px 14px;
}
.area {
  min-height: 120px;
  padding: 10px 14px;
  resize: vertical;
  font-family: ui-monospace, 'Cascadia Code', monospace;
  font-size: var(--t-s);
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-xs);
  line-height: 1.4;
}
.hint code {
  font-size: 0.95em;
}
.err {
  color: var(--danger);
  font-size: var(--t-s);
}
.look {
  display: grid;
  gap: 10px;
  padding: 10px 14px;
  border-radius: var(--radius-s);
  border: 1px solid var(--line);
}
.look summary {
  cursor: pointer;
  font-weight: 700;
  font-size: var(--t-s);
}
.look[open] summary {
  margin-bottom: 8px;
}
.tap {
  display: grid;
  gap: 8px;
  margin-bottom: 10px;
}
.action {
  display: grid;
  gap: 8px;
  padding: 10px;
  border-radius: var(--radius-s);
  background: var(--surface-2);
}
.targets {
  min-height: 90px;
}
.cond {
  display: grid;
  grid-template-columns: 1.4fr 1fr 1fr auto;
  gap: 8px;
  align-items: center;
  margin-bottom: 8px;
}
.lbl {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
</style>
