<script setup lang="ts">
// Energy (docs/energy.md): what came from the grid and the sun, what went back, and what the
// home and each device used, by the hour, day or month, with gas and water. The meters are
// chosen once (Home Assistant's energy settings); the figures are their long-term statistics.
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import {
  amount,
  applyChoice,
  choiceOf,
  ENERGY_UNITS,
  PERIOD_KINDS,
  periodStart,
  periodTitle,
  shift,
  statIds,
  statPeriod,
  summarize,
  VOLUME_UNITS,
  type Bar,
  type Choice,
  type EnergyIssue,
  type EnergyPrefs,
  type PeriodKind,
  type StatMeta,
  type StatRow,
} from '@/energy/model'

const hass = useHass()
const toasts = useToasts()
const why = (e: unknown) => (e as { message?: string })?.message ?? String(e)

/** undefined while loading; null when no meters are chosen yet. */
const prefs = ref<EnergyPrefs | null | undefined>(undefined)
const unsupported = ref(false)
const meta = ref<Record<string, StatMeta>>({})
const stats = ref<Record<string, StatRow[]>>({})
const issues = ref<{ id: string; type: string }[]>([])
const kind = ref<PeriodKind>('day')
const start = ref(periodStart('day', new Date()))
const loading = ref(false)
const editing = ref(false)
const asTable = ref(false)
const hover = ref<number | null>(null)

async function send<T>(msg: Record<string, unknown>): Promise<T> {
  const c = hass.conn
  if (!c) throw new Error('Not connected')
  return c.sendMessagePromise<T>(msg as { type: string })
}

async function loadPrefs() {
  if (!hass.conn) return
  try {
    prefs.value = await send<EnergyPrefs>({ type: 'energy/get_prefs' })
  } catch (e) {
    const code = (e as { code?: string }).code
    if (code === 'unknown_command') unsupported.value = true
    prefs.value = null
    if (code && code !== 'not_found' && code !== 'unknown_command') toasts.push(`Couldn't load the energy settings: ${why(e)}`, 'error')
  }
  if (prefs.value) {
    void loadStats()
    void loadIssues()
  }
}

let asked = 0
async function loadStats() {
  const p = prefs.value
  if (!p) return
  const ids = statIds(p)
  if (!ids.length) {
    stats.value = {}
    return
  }
  const n = ++asked
  loading.value = true
  try {
    const [m, s] = await Promise.all([
      send<StatMeta[]>({ type: 'recorder/get_statistics_metadata', statistic_ids: ids }),
      send<Record<string, StatRow[]>>({
        type: 'recorder/statistics_during_period',
        start_time: start.value.toISOString(),
        end_time: shift(kind.value, start.value, 1).toISOString(),
        statistic_ids: ids,
        period: statPeriod(kind.value),
        types: ['change'],
      }),
    ])
    if (n !== asked) return
    meta.value = Object.fromEntries(m.map((x) => [x.statistic_id, x]))
    stats.value = s
  } catch (e) {
    if (n === asked) toasts.push(`Couldn't load the figures: ${why(e)}`, 'error')
  } finally {
    if (n === asked) loading.value = false
  }
}

async function loadIssues() {
  try {
    const v = await send<{ energy_sources: EnergyIssue[][]; device_consumption: EnergyIssue[][] }>({ type: 'energy/validate' })
    issues.value = [...v.energy_sources, ...v.device_consumption].flat().flatMap((i) => i.affected_entities.map(([id]) => ({ id, type: i.type })))
  } catch {
    issues.value = []
  }
}

onMounted(loadPrefs)
watch(() => hass.conn, loadPrefs)
watch([kind, start], loadStats)

function pick(k: PeriodKind) {
  kind.value = k
  start.value = periodStart(k, new Date())
}
const atNow = computed(() => start.value.getTime() === periodStart(kind.value, new Date()).getTime())
const title = computed(() => periodTitle(kind.value, start.value))

const name = (id: string) => (hass.entities[id]?.attributes.friendly_name as string | undefined) ?? id
const sum = computed(() => (prefs.value ? summarize(prefs.value, meta.value, stats.value, kind.value, start.value) : null))

const ISSUE_TEXT: Record<string, string> = {
  entity_not_defined: "isn't there",
  entity_unavailable: 'is unavailable',
  entity_state_non_numeric: "doesn't show a number",
  entity_unexpected_unit_energy: "isn't measured in kWh or another energy unit",
  entity_unexpected_unit_gas: "isn't measured in an energy or volume unit",
  entity_unexpected_unit_water: "isn't measured in a volume unit",
  entity_unexpected_state_class: 'needs a state_class of total or total_increasing',
  statistics_not_defined: 'has no statistics yet; they come every five minutes',
}

// ---- tiles ----
const tiles = computed(() => {
  const s = sum.value
  if (!s) return []
  const t = s.total
  const out: { key: string; label: string; value: string; unit: string; hint?: string }[] = []
  if (s.has.grid || s.has.solar || s.has.battery) out.push({ key: 'home', label: 'Home used', value: amount(t.home), unit: 'kWh' })
  if (s.has.grid) out.push({ key: 'grid-in', label: 'From the grid', value: amount(t.gridIn), unit: 'kWh' })
  if (s.has.gridOut) out.push({ key: 'grid-out', label: 'To the grid', value: amount(t.gridOut), unit: 'kWh' })
  if (s.has.solar) out.push({ key: 'solar', label: 'Solar made', value: amount(t.solar), unit: 'kWh', hint: t.solar > 0 ? `${Math.round((100 * t.solarUsed) / t.solar)}% used here` : undefined })
  if (s.has.battery) out.push({ key: 'battery', label: 'Battery in / out', value: `${amount(t.batteryIn)} / ${amount(t.batteryOut)}`, unit: 'kWh' })
  if (s.selfSufficiency != null && (s.has.solar || s.has.battery)) out.push({ key: 'self', label: 'Self-sufficient', value: String(Math.round(s.selfSufficiency * 100)), unit: '%' })
  if (s.has.gas) out.push({ key: 'gas', label: 'Gas', value: amount(t.gas), unit: s.gasUnit ?? '' })
  if (s.has.water) out.push({ key: 'water', label: 'Water', value: amount(t.water), unit: s.waterUnit ?? '' })
  if (s.cost != null) out.push({ key: 'cost', label: 'Cost', value: s.cost.toLocaleString([], { style: 'currency', currency: hass.config?.currency || 'EUR' }), unit: '' })
  return out
})

// ---- chart ----
/** The chart is drawn at its real width, so its text stays readable on a phone. */
const plotEl = ref<HTMLElement | null>(null)
const width = ref(720)
let sizer: ResizeObserver | null = null
watch(plotEl, (el) => {
  sizer?.disconnect()
  if (el && typeof ResizeObserver !== 'undefined') {
    sizer = new ResizeObserver(() => (width.value = Math.max(280, el.clientWidth || 720)))
    sizer.observe(el)
  }
})
onBeforeUnmount(() => sizer?.disconnect())
const H = 240
const LEFT = 44
const TOP = 12
const BOTTOM = 24
interface Seg {
  key: string
  y: number
  h: number
}
const series = computed(() => {
  const s = sum.value
  if (!s) return []
  const out: { key: string; label: string; of: (b: Bar) => number }[] = []
  if (s.has.solar) out.push({ key: 'solar', label: 'Solar used here', of: (b) => b.solarUsed })
  if (s.has.battery) out.push({ key: 'battery', label: 'From the battery', of: (b) => b.batteryOut })
  if (s.has.grid) out.push({ key: 'grid', label: 'From the grid', of: (b) => b.gridIn })
  return out
})
const chart = computed(() => {
  const s = sum.value
  if (!s) return null
  const up = Math.max(0, ...s.bars.map((b) => series.value.reduce((n, x) => n + x.of(b), 0)))
  const down = s.has.gridOut ? Math.max(0, ...s.bars.map((b) => b.gridOut)) : 0
  const span = up + down || 1
  const plot = H - TOP - BOTTOM
  const k = plot / span
  const zero = TOP + up * k
  const W = width.value
  const band = (W - LEFT) / s.bars.length
  const bw = Math.max(2, Math.min(28, band * 0.68))
  const bars = s.bars.map((b, i) => {
    const x = LEFT + i * band + (band - bw) / 2
    let y = zero
    const segs: Seg[] = []
    for (const x2 of series.value) {
      const h = x2.of(b) * k
      if (h <= 0) continue
      y -= h
      // 2px gap between stacked segments.
      segs.push({ key: x2.key, y, h: Math.max(0, h - (segs.length ? 2 : 0)) })
    }
    if (b.gridOut > 0) segs.push({ key: 'out', y: zero + 2, h: Math.max(0, b.gridOut * k - 2) })
    return { x, segs, band, i, label: b.label }
  })
  // Recessive grid: three steps above zero, one below if anything went back.
  const step = nice(up / 3 || 1)
  const ticks: { y: number; label: string }[] = []
  for (let v = 0; v <= up + 1e-9; v += step) ticks.push({ y: zero - v * k, label: amount(v) })
  if (down > 0) ticks.push({ y: zero + down * k, label: `−${amount(down)}` })
  const every = Math.ceil(s.bars.length / Math.max(3, Math.floor(W / 60)))
  return { bars, zero, bw, ticks, every, W }
})

function nice(v: number): number {
  const p = 10 ** Math.floor(Math.log10(v))
  const m = v / p
  return (m <= 1 ? 1 : m <= 2 ? 2 : m <= 5 ? 5 : 10) * p
}

const hovered = computed(() => (hover.value == null || !sum.value ? null : sum.value.bars[hover.value]))
const tipLeft = computed(() => {
  const b = hover.value == null ? undefined : chart.value?.bars[hover.value]
  return b && chart.value ? ((b.x + chart.value.bw / 2) / chart.value.W) * 100 : 0
})

// ---- devices ----
const deviceMax = computed(() => Math.max(1e-9, ...(sum.value?.devices.map((d) => d.kwh) ?? [0]), sum.value?.untracked ?? 0))

// ---- choosing meters ----
const candidates = ref<StatMeta[]>([])
const choice = reactive<Choice>(choiceOf(null))
const saving = ref(false)

async function edit() {
  Object.assign(choice, choiceOf(prefs.value ?? null))
  editing.value = true
  try {
    candidates.value = await send<StatMeta[]>({ type: 'recorder/list_statistic_ids', statistic_type: 'sum' })
  } catch (e) {
    toasts.push(`Couldn't list the meters: ${why(e)}`, 'error')
  }
}
const unitOf = (m: StatMeta) => m.statistics_unit_of_measurement ?? ''
const electric = computed(() => candidates.value.filter((m) => ENERGY_UNITS.includes(unitOf(m))))
const gasMeters = computed(() => candidates.value.filter((m) => ENERGY_UNITS.includes(unitOf(m)) || VOLUME_UNITS.includes(unitOf(m))))
const waterMeters = computed(() => candidates.value.filter((m) => VOLUME_UNITS.includes(unitOf(m))))
const sourceIds = computed(() => new Set([choice.gridIn, choice.gridOut, choice.solar, choice.batteryIn, choice.batteryOut].filter(Boolean)))
const deviceCandidates = computed(() => electric.value.filter((m) => !sourceIds.value.has(m.statistic_id)))

function toggleDevice(id: string, on: boolean) {
  choice.devices = on ? [...choice.devices, id] : choice.devices.filter((d) => d !== id)
}

async function save() {
  saving.value = true
  try {
    const next = applyChoice(prefs.value ?? null, { ...choice, devices: choice.devices.filter((d) => !sourceIds.value.has(d)) })
    prefs.value = await send<EnergyPrefs>({ type: 'energy/save_prefs', ...next })
    editing.value = false
    toasts.push('Saved', 'success')
    void loadStats()
    void loadIssues()
  } catch (e) {
    toasts.push(`Couldn't save: ${why(e)}`, 'error')
  } finally {
    saving.value = false
  }
}

const meterFields = computed(() => [
  { key: 'gridIn' as const, label: 'Energy from the grid', options: electric.value },
  { key: 'gridOut' as const, label: 'Energy sent back to the grid', options: electric.value },
  { key: 'solar' as const, label: 'Solar production', options: electric.value },
  { key: 'batteryIn' as const, label: 'Into a battery', options: electric.value },
  { key: 'batteryOut' as const, label: 'Out of a battery', options: electric.value },
  { key: 'gas' as const, label: 'Gas', options: gasMeters.value },
  { key: 'water' as const, label: 'Water', options: waterMeters.value },
])
</script>

<template>
  <div class="page energy">
    <header class="head">
      <div>
        <h1>Energy<NewPip id="energy" /></h1>
        <p class="sub">What came from the grid and the sun, what went back, and what the home and each device used.</p>
      </div>
      <button v-if="prefs && !editing" type="button" class="btn" data-testid="energy-edit" @click="edit"><Icon name="sliders" :size="18" />Choose meters</button>
    </header>

    <div v-if="unsupported" class="card unsupported">
      <Icon name="leaf" :size="28" />
      <div>
        <h2>This server doesn't keep energy figures</h2>
        <p>It speaks the Home Assistant API but not its energy commands. Runewatt servers have them from v0.3.70.</p>
      </div>
    </div>

    <section v-else-if="editing || prefs === null" class="card setup" data-testid="energy-setup" aria-label="Choose meters">
      <template v-if="!editing">
        <h2>Choose your meters</h2>
        <p class="hint">
          Pick the sensors that count energy from the grid, solar panels, a battery, gas and water, and the devices to show. Any sensor with a <code>state_class</code> of
          <code>total_increasing</code> works. Its figures start once it's chosen, and history before that comes from the hourly statistics Runewatt keeps.
        </p>
        <div><button type="button" class="btn btn-primary" data-testid="energy-start" @click="edit">Choose meters</button></div>
      </template>
      <template v-else>
        <h2>Meters</h2>
        <p v-if="!candidates.length" class="hint">
          No meters yet. Sensors with a <code>state_class</code> of <code>total</code> or <code>total_increasing</code> show up here once their first statistics are kept, within five
          minutes of Runewatt seeing them.
        </p>
        <div class="fields">
          <label v-for="f in meterFields" :key="f.key" class="field">
            <span>{{ f.label }}</span>
            <select v-model="choice[f.key]" class="input" :data-testid="`energy-meter-${f.key}`">
              <option value="">None</option>
              <option v-for="m in f.options" :key="m.statistic_id" :value="m.statistic_id">{{ name(m.statistic_id) }} ({{ unitOf(m) }})</option>
            </select>
          </label>
          <label class="field">
            <span>Price per kWh from the grid</span>
            <input v-model="choice.price" class="input" type="number" min="0" step="0.001" inputmode="decimal" placeholder="Optional" data-testid="energy-price" />
          </label>
        </div>
        <fieldset v-if="deviceCandidates.length" class="devices-pick">
          <legend>Devices to show</legend>
          <label v-for="m in deviceCandidates" :key="m.statistic_id" class="check">
            <input type="checkbox" :checked="choice.devices.includes(m.statistic_id)" :data-testid="`energy-device-${m.statistic_id}`" @change="toggleDevice(m.statistic_id, ($event.target as HTMLInputElement).checked)" />
            {{ name(m.statistic_id) }}
          </label>
        </fieldset>
        <div class="actions">
          <button type="button" class="btn btn-primary" :disabled="saving" data-testid="energy-save" @click="save">{{ saving ? 'Saving…' : 'Save' }}</button>
          <button v-if="prefs" type="button" class="btn" @click="editing = false">Cancel</button>
        </div>
      </template>
    </section>

    <template v-else-if="prefs && sum">
      <div class="bar" role="group" aria-label="Period">
        <div class="kinds">
          <button v-for="k in PERIOD_KINDS" :key="k" type="button" class="kind" :aria-pressed="kind === k" :data-testid="`energy-kind-${k}`" @click="pick(k)">
            {{ { day: 'Day', week: 'Week', month: 'Month', year: 'Year' }[k] }}
          </button>
        </div>
        <div class="nav">
          <button type="button" class="icon-btn" aria-label="Earlier" data-testid="energy-prev" @click="start = shift(kind, start, -1)"><Icon name="prev" :size="18" /></button>
          <span class="title" data-testid="energy-title">{{ title }}</span>
          <button type="button" class="icon-btn" aria-label="Later" :disabled="atNow" data-testid="energy-next" @click="start = shift(kind, start, 1)"><Icon name="next" :size="18" /></button>
          <button v-if="!atNow" type="button" class="btn btn-small" @click="pick(kind)">Now</button>
        </div>
      </div>

      <ul v-if="issues.length" class="issues" data-testid="energy-issues">
        <li v-for="i in issues" :key="i.id + i.type"><Icon name="alert" :size="16" />{{ name(i.id) }} {{ ISSUE_TEXT[i.type] ?? i.type }}.</li>
      </ul>

      <ul class="tiles" :aria-busy="loading">
        <li v-for="t in tiles" :key="t.key" class="tile" :data-testid="`energy-tile-${t.key}`">
          <span class="tlabel">{{ t.label }}</span>
          <span class="tvalue">{{ t.value }}<small v-if="t.unit">{{ t.unit }}</small></span>
          <span v-if="t.hint" class="thint">{{ t.hint }}</span>
        </li>
      </ul>

      <section v-if="series.length && chart" class="card chart" data-testid="energy-chart" aria-label="Electricity">
        <div class="chead">
          <h2>Electricity</h2>
          <button type="button" class="btn btn-small" :aria-pressed="asTable" data-testid="energy-table-toggle" @click="asTable = !asTable">{{ asTable ? 'Show the chart' : 'Show as a table' }}</button>
        </div>
        <ul class="legend">
          <li v-for="s in series" :key="s.key"><span class="swatch" :class="`c-${s.key}`"></span>{{ s.label }}</li>
          <li v-if="sum.has.gridOut"><span class="swatch c-out"></span>To the grid</li>
          <li class="unit">kWh</li>
        </ul>
        <div v-if="!asTable" ref="plotEl" class="plot" @mouseleave="hover = null">
          <svg :viewBox="`0 0 ${chart.W} ${H}`" role="img" :aria-label="`Electricity by ${kind === 'day' ? 'hour' : kind === 'year' ? 'month' : 'day'}, ${title}`">
            <g class="grid">
              <g v-for="t in chart.ticks" :key="t.y">
                <line :x1="LEFT" :x2="chart.W" :y1="t.y" :y2="t.y" />
                <text :x="LEFT - 6" :y="t.y + 4" text-anchor="end">{{ t.label }}</text>
              </g>
            </g>
            <g v-for="b in chart.bars" :key="b.i" class="col" :class="{ dim: hover != null && hover !== b.i }">
              <rect v-for="s in b.segs" :key="s.key" :class="`c-${s.key}`" :x="b.x" :y="s.y" :width="chart.bw" :height="s.h" rx="2" />
              <text v-if="b.i % chart.every === 0" class="xl" :x="b.x + chart.bw / 2" :y="H - 6" text-anchor="middle">{{ b.label }}</text>
              <rect class="hit" :x="b.x - (b.band - chart.bw) / 2" :y="0" :width="b.band" :height="H" tabindex="0" :aria-label="b.label" @mouseenter="hover = b.i" @focus="hover = b.i" @blur="hover = null" />
            </g>
            <line class="zero" :x1="LEFT" :x2="chart.W" :y1="chart.zero" :y2="chart.zero" />
          </svg>
          <div v-if="hovered" class="tip" :style="{ left: `${tipLeft}%` }" role="status" data-testid="energy-tip">
            <strong>{{ hovered.label }}</strong>
            <span>Home used {{ amount(hovered.home) }} kWh</span>
            <span v-if="sum.has.grid"><i class="swatch c-grid"></i>From the grid {{ amount(hovered.gridIn) }}</span>
            <span v-if="sum.has.solar"><i class="swatch c-solar"></i>Solar used {{ amount(hovered.solarUsed) }} of {{ amount(hovered.solar) }}</span>
            <span v-if="sum.has.battery"><i class="swatch c-battery"></i>From the battery {{ amount(hovered.batteryOut) }}</span>
            <span v-if="sum.has.gridOut"><i class="swatch c-out"></i>To the grid {{ amount(hovered.gridOut) }}</span>
          </div>
        </div>
        <div v-else class="table-wrap">
          <table data-testid="energy-table">
            <thead>
              <tr>
                <th scope="col">{{ kind === 'day' ? 'Hour' : kind === 'year' ? 'Month' : 'Day' }}</th>
                <th scope="col">Home used</th>
                <th v-if="sum.has.grid" scope="col">From the grid</th>
                <th v-if="sum.has.gridOut" scope="col">To the grid</th>
                <th v-if="sum.has.solar" scope="col">Solar</th>
                <th v-if="sum.has.battery" scope="col">Battery in / out</th>
                <th v-if="sum.has.gas" scope="col">Gas ({{ sum.gasUnit }})</th>
                <th v-if="sum.has.water" scope="col">Water ({{ sum.waterUnit }})</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="b in sum.bars" :key="b.start">
                <th scope="row">{{ b.label }}</th>
                <td>{{ amount(b.home) }}</td>
                <td v-if="sum.has.grid">{{ amount(b.gridIn) }}</td>
                <td v-if="sum.has.gridOut">{{ amount(b.gridOut) }}</td>
                <td v-if="sum.has.solar">{{ amount(b.solar) }}</td>
                <td v-if="sum.has.battery">{{ amount(b.batteryIn) }} / {{ amount(b.batteryOut) }}</td>
                <td v-if="sum.has.gas">{{ amount(b.gas) }}</td>
                <td v-if="sum.has.water">{{ amount(b.water) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <section v-if="sum.devices.length" class="card devices" data-testid="energy-devices" aria-label="Devices">
        <h2>Devices</h2>
        <ul>
          <li v-for="d in sum.devices" :key="d.id">
            <span class="dname">{{ d.name || name(d.id) }}</span>
            <span class="dbar"><span :style="{ width: `${(100 * d.kwh) / deviceMax}%` }"></span></span>
            <span class="dval">{{ amount(d.kwh) }} kWh</span>
          </li>
          <li v-if="sum.untracked > 0" class="untracked">
            <span class="dname">Everything else</span>
            <span class="dbar"><span :style="{ width: `${(100 * sum.untracked) / deviceMax}%` }"></span></span>
            <span class="dval">{{ amount(sum.untracked) }} kWh</span>
          </li>
        </ul>
      </section>

      <p v-if="!loading && !Object.keys(stats).length" class="hint none" data-testid="energy-empty">Nothing measured in this period. Figures start once a meter has been chosen and Runewatt has seen it count.</p>
    </template>
  </div>
</template>

<style scoped>
.energy {
  max-width: 1100px;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 16px;
  /* Validated categorical slots (blue, yellow, aqua, violet), stepped for each scheme. */
  --c-grid: light-dark(#257de0, #338ced);
  --c-solar: light-dark(#f2a600, #d28e05);
  --c-battery: light-dark(#00b894, #00a888);
  --c-out: light-dark(#6a4ce2, #9887ef);
}
.head {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 20px;
  flex-wrap: wrap;
}
.head h1 {
  font-size: var(--t-3xl);
  font-stretch: 85%;
}
.sub {
  color: var(--ink-muted);
  margin-top: 6px;
  max-width: 62ch;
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
  min-width: 0;
}
.card h2 {
  font-size: var(--t-l);
}
.unsupported {
  grid-template-columns: auto 1fr;
}
.unsupported p,
.hint {
  color: var(--ink-muted);
}
.fields {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 12px 16px;
}
.devices-pick {
  border: 0;
  padding: 0;
  margin: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 8px 18px;
}
.devices-pick legend {
  font-weight: 600;
  margin-bottom: 6px;
}
.check {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-height: 36px;
}
.actions {
  display: flex;
  gap: 8px;
}
.bar {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
}
.kinds {
  display: inline-flex;
  padding: 3px;
  border-radius: 99px;
  background: var(--surface);
  border: 1px solid var(--line);
}
.kind {
  min-height: 36px;
  padding: 0 16px;
  border-radius: 99px;
  background: none;
  border: 0;
  color: var(--ink-muted);
}
.kind[aria-pressed='true'] {
  background: var(--accent-soft);
  color: var(--ink);
  font-weight: 600;
}
.nav {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}
.nav .title {
  font-weight: 600;
  min-width: 14ch;
  text-align: center;
}
.icon-btn {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: 50%;
  border: 1px solid var(--line);
  background: var(--surface);
  color: var(--ink);
}
.icon-btn:disabled {
  opacity: 0.4;
}
.issues {
  list-style: none;
  margin: 0;
  padding: 12px 16px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
  display: grid;
  gap: 4px;
}
.issues li {
  display: flex;
  gap: 8px;
  align-items: center;
}
.tiles {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(160px, 1fr));
  gap: 10px;
}
.tile {
  display: grid;
  gap: 2px;
  padding: 14px 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  border: var(--outline);
}
.tlabel,
.thint {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.tvalue {
  font-family: var(--font-display);
  font-size: var(--t-2xl);
  font-variant-numeric: tabular-nums;
}
.tvalue small {
  margin-left: 0.25em;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.chead {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
}
.legend {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 6px 16px;
  font-size: var(--t-s);
}
.legend li {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.legend .unit {
  color: var(--ink-muted);
  margin-left: auto;
}
.swatch {
  display: inline-block;
  width: 10px;
  height: 10px;
  border-radius: 3px;
}
.swatch.c-grid,
rect.c-grid {
  background: var(--c-grid);
  fill: var(--c-grid);
}
.swatch.c-solar,
rect.c-solar {
  background: var(--c-solar);
  fill: var(--c-solar);
}
.swatch.c-battery,
rect.c-battery {
  background: var(--c-battery);
  fill: var(--c-battery);
}
.swatch.c-out,
rect.c-out {
  background: var(--c-out);
  fill: var(--c-out);
}
.plot {
  position: relative;
}
.plot svg {
  width: 100%;
  height: auto;
  display: block;
  overflow: visible;
}
.grid line {
  stroke: var(--line);
  stroke-width: 1;
}
.grid text,
.xl {
  fill: var(--ink-muted);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}
.zero {
  stroke: var(--ink-faint, var(--line));
  stroke-width: 1;
}
.col rect:not(.hit) {
  transition: opacity 0.15s var(--ease-out);
}
.col.dim rect:not(.hit) {
  opacity: 0.45;
}
.hit {
  fill: transparent;
  outline: none;
}
.hit:focus-visible {
  stroke: var(--focus);
  stroke-width: 2;
}
.tip {
  position: absolute;
  top: 0;
  transform: translateX(-50%);
  display: grid;
  gap: 2px;
  padding: 8px 10px;
  border-radius: var(--radius-s);
  background: var(--surface-solid);
  border: 1px solid var(--line);
  box-shadow: var(--shadow);
  font-size: var(--t-s);
  pointer-events: none;
  white-space: nowrap;
  z-index: 2;
}
.tip span {
  display: flex;
  align-items: center;
  gap: 6px;
}
.table-wrap {
  overflow-x: auto;
}
table {
  border-collapse: collapse;
  width: 100%;
  font-variant-numeric: tabular-nums;
  font-size: var(--t-s);
}
th,
td {
  padding: 6px 10px;
  text-align: right;
  border-bottom: 1px solid var(--line);
}
th:first-child {
  text-align: left;
}
.devices ul {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
}
.devices li {
  display: grid;
  grid-template-columns: minmax(8ch, 14rem) 1fr auto;
  align-items: center;
  gap: 12px;
}
.dbar {
  height: 10px;
  border-radius: 99px;
  background: var(--line);
  overflow: hidden;
}
.dbar span {
  display: block;
  height: 100%;
  border-radius: 99px;
  background: var(--c-grid);
}
.untracked .dbar span {
  background: var(--ink-faint, var(--ink-muted));
}
.dval {
  font-variant-numeric: tabular-nums;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.none {
  text-align: center;
}
</style>
