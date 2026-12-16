<script setup lang="ts">
// Energy (docs/energy.md): what came from the grid and the sun, what went back, and what the
// home and each device used, by the hour, day or month, with gas and water. The meters are
// chosen once (Home Assistant's energy settings); the figures are their long-term statistics.
// Prices can follow a rate plan or a price sensor, costed hour by hour on the server
// (`runewatt/energy/cost`), and a solar forecast can be shown beside what the panels made.
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import RatePlanEditor from '@/components/energy/RatePlanEditor.vue'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { useToasts } from '@/stores/toasts'
import { locale, slotted, t as tr, type Key } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
import {
  amount,
  applyChoice,
  choiceOf,
  ENERGY_UNITS,
  forecastDay,
  forecastFor,
  forecastHours,
  periodProblem,
  PERIOD_KINDS,
  periodStart,
  periodTitle,
  shift,
  slots,
  statIds,
  statPeriod,
  summarize,
  VOLUME_UNITS,
  type Bar,
  type Choice,
  type CostResult,
  type EnergyIssue,
  type EnergyPrefs,
  type PeriodKind,
  type PriceMode,
  type RateNow,
  type Rates,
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
  if (!c) throw new Error(tr('aus.not_connected'))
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
    if (code && code !== 'not_found' && code !== 'unknown_command') toasts.push(tr('eg.prefs_failed', { error: why(e) }), 'error')
  }
  if (prefs.value) {
    void loadStats()
    void loadIssues()
    void loadRates()
  } else if (!unsupported.value) void lookForMeters()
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
  void loadCost()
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
    if (n === asked) toasts.push(tr('eg.load_failed', { error: why(e) }), 'error')
  } finally {
    if (n === asked) loading.value = false
  }
}

// ---- cost and rates, from the server ----
/** The cost of the period shown, hour by hour at the rate in force; null when the server can't say (fixed prices are used then). */
const cost = ref<CostResult | null>(null)
/** Whether the server costs energy itself (a Home Assistant server doesn't). */
const serverCost = ref(false)
let costAsked = 0
async function loadCost() {
  const n = ++costAsked
  const ss = slots(kind.value, start.value)
  cost.value = null
  if (!ss.length) return
  try {
    const v = await send<CostResult>({ type: 'runewatt/energy/cost', bounds: [ss[0]!.start, ...ss.map((x) => x.end)] })
    if (n !== costAsked) return
    cost.value = v
    serverCost.value = true
  } catch {
    if (n === costAsked) serverCost.value = false
  }
}

const rates = ref<Rates | null>(null)
let rateTimer: ReturnType<typeof setTimeout> | undefined
/** The rate now; asked again when it next changes (and at least hourly). */
async function loadRates() {
  clearTimeout(rateTimer)
  try {
    rates.value = await send<Rates>({ type: 'runewatt/energy/rates' })
  } catch {
    rates.value = null
    return
  }
  const changes = [rates.value.import.next?.at, rates.value.export.next?.at].filter((x): x is string => !!x).map((x) => Date.parse(x) - Date.now() + 2000)
  rateTimer = setTimeout(() => void loadRates(), Math.max(30_000, Math.min(3_600_000, ...changes)))
}
onBeforeUnmount(() => clearTimeout(rateTimer))

const currency = computed(() => cost.value?.currency || rates.value?.currency || hass.config?.currency || 'EUR')
const money = (v: number) => v.toLocaleString(locale.value, { style: 'currency', currency: currency.value })
/** A price per kWh: to the tenth of a cent where it matters. */
const perKwh = (v: number) => `${v.toLocaleString(locale.value, { style: 'currency', currency: currency.value, minimumFractionDigits: 2, maximumFractionDigits: 4 })}/kWh`
/** When a rate changes: the time today, the weekday this week, the date after that. */
function when(at: string): string {
  const t = new Date(at)
  const now = new Date()
  const days = Math.round((periodStart('day', t).getTime() - periodStart('day', now).getTime()) / 86_400_000)
  const time = t.toLocaleTimeString(locale.value, { hour: '2-digit', minute: '2-digit' })
  if (days === 0) return time
  if (days > 0 && days < 7) return `${t.toLocaleDateString(locale.value, { weekday: 'short' })} ${time}`
  return `${t.toLocaleDateString(locale.value, { day: 'numeric', month: 'short' })} ${time}`
}
const rateLines = computed(() => {
  const r = rates.value
  if (!r) return []
  return (['import', 'export'] as const)
    .map((k) => ({ k, label: tr(k === 'import' ? 'eg.rate_buy' : 'eg.rate_sell'), now: r[k] }))
    .filter((x) => x.now.source != null)
})
function rateSource(r: RateNow): string {
  if (r.source === 'entity') return tr('eg.rate_from', { name: name(r.entity_id ?? '') })
  if (r.source === 'plan') return r.period ?? tr('eg.rate_standard')
  return tr('eg.rate_fixed')
}
function rateNext(n: NonNullable<RateNow['next']>): string {
  if (n.price == null) return tr('eg.rate_next_none', { time: when(n.at) })
  return n.period ? tr('eg.rate_next_named', { period: n.period, price: perKwh(n.price), time: when(n.at) }) : tr('eg.rate_next', { price: perKwh(n.price), time: when(n.at) })
}

// ---- solar forecast ----
const forecastId = computed(() => prefs.value?.solar_forecast_entities?.[0] ?? '')
const fcHours = computed(() => forecastHours(hass.entities[forecastId.value]?.attributes.forecast))
/** The forecast for each bar, where there is one. */
const fcBars = computed(() => (sum.value && fcHours.value.length ? forecastFor(sum.value.bars, fcHours.value) : null))
const hasForecast = computed(() => !!fcBars.value?.some((v) => v != null))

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

const ISSUE_TEXT: Record<string, Key> = {
  entity_not_defined: 'eg.i_not_defined',
  entity_unavailable: 'eg.i_unavailable',
  entity_state_non_numeric: 'eg.i_non_numeric',
  entity_unexpected_unit_energy: 'eg.i_unit_energy',
  entity_unexpected_unit_gas: 'eg.i_unit_gas',
  entity_unexpected_unit_water: 'eg.i_unit_water',
  entity_unexpected_state_class: 'eg.i_state_class',
  statistics_not_defined: 'eg.i_no_statistics',
}
const issueText = (i: { id: string; type: string }) => (ISSUE_TEXT[i.type] ? tr(ISSUE_TEXT[i.type]!, { name: name(i.id) }) : `${name(i.id)} ${i.type}.`)
const KINDS: Record<PeriodKind, Key> = { day: 'eg.k_day', week: 'eg.k_week', month: 'eg.k_month', year: 'eg.k_year' }

// ---- tiles ----
const tiles = computed(() => {
  const s = sum.value
  if (!s) return []
  const t = s.total
  const out: { key: string; label: string; value: string; unit: string; hint?: string }[] = []
  if (s.has.grid || s.has.solar || s.has.battery) out.push({ key: 'home', label: tr('eg.home_used'), value: amount(t.home), unit: 'kWh' })
  if (s.has.grid) out.push({ key: 'grid-in', label: tr('eg.from_grid'), value: amount(t.gridIn), unit: 'kWh' })
  if (s.has.gridOut) out.push({ key: 'grid-out', label: tr('eg.to_grid'), value: amount(t.gridOut), unit: 'kWh' })
  if (s.has.solar) out.push({ key: 'solar', label: tr('eg.solar_made'), value: amount(t.solar), unit: 'kWh', hint: t.solar > 0 ? tr('eg.used_here', { pct: Math.round((100 * t.solarUsed) / t.solar) }) : undefined })
  if (s.has.battery) out.push({ key: 'battery', label: tr('eg.battery_io'), value: `${amount(t.batteryIn)} / ${amount(t.batteryOut)}`, unit: 'kWh' })
  if (s.selfSufficiency != null && (s.has.solar || s.has.battery)) out.push({ key: 'self', label: tr('eg.self'), value: String(Math.round(s.selfSufficiency * 100)), unit: '%' })
  if (s.has.gas) out.push({ key: 'gas', label: tr('eg.gas'), value: amount(t.gas), unit: s.gasUnit ?? '' })
  if (s.has.water) out.push({ key: 'water', label: tr('eg.water'), value: amount(t.water), unit: s.waterUnit ?? '' })
  // The server's cost when it gives one (rate plans, price sensors); fixed prices otherwise.
  const c = cost.value ? cost.value.total : serverCost.value ? null : s.cost
  const unpriced = cost.value?.unpriced_hours ?? 0
  if (c != null) out.push({ key: 'cost', label: tr('eg.cost'), value: money(c), unit: '', hint: unpriced ? tr('eg.unpriced', { count: unpriced }) : undefined })
  if (fcHours.value.length && atNow.value) {
    const today = forecastDay(fcHours.value, new Date())
    const tomorrow = forecastDay(fcHours.value, shift('day', periodStart('day', new Date()), 1))
    if (today != null || tomorrow != null) {
      out.push({ key: 'forecast', label: tr('eg.forecast_today'), value: today == null ? '–' : amount(today), unit: 'kWh', hint: tomorrow != null ? tr('eg.forecast_tomorrow', { v: amount(tomorrow) }) : undefined })
    }
  }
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
  if (s.has.solar) out.push({ key: 'solar', label: tr('eg.solar_used_here'), of: (b) => b.solarUsed })
  if (s.has.battery) out.push({ key: 'battery', label: tr('eg.from_battery'), of: (b) => b.batteryOut })
  if (s.has.grid) out.push({ key: 'grid', label: tr('eg.from_grid'), of: (b) => b.gridIn })
  return out
})
const chart = computed(() => {
  const s = sum.value
  if (!s) return null
  const fc = fcBars.value
  const up = Math.max(0, ...s.bars.map((b) => series.value.reduce((n, x) => n + x.of(b), 0)), ...(fc ?? []).map((v) => v ?? 0))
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
  // The forecast: a dashed line through each bar's middle, broken where there's none.
  const fcLines: string[] = []
  let line: string[] = []
  bars.forEach((b, i) => {
    const v = fc?.[i]
    if (v == null) {
      if (line.length) fcLines.push(line.join(' '))
      line = []
    } else line.push(`${(b.x + bw / 2).toFixed(1)},${(zero - v * k).toFixed(1)}`)
  })
  if (line.length) fcLines.push(line.join(' '))
  const fcDots = bars.flatMap((b, i) => (fc?.[i] == null ? [] : [{ i, cx: b.x + bw / 2, cy: zero - fc[i]! * k }]))
  // Recessive grid: three steps above zero, one below if anything went back.
  const step = nice(up / 3 || 1)
  const ticks: { y: number; label: string }[] = []
  for (let v = 0; v <= up + 1e-9; v += step) ticks.push({ y: zero - v * k, label: amount(v) })
  if (down > 0) ticks.push({ y: zero + down * k, label: `−${amount(down)}` })
  const every = Math.ceil(s.bars.length / Math.max(3, Math.floor(W / 60)))
  return { bars, zero, bw, ticks, every, W, fcLines, fcDots }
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
const busy = useBusy()

async function edit() {
  Object.assign(choice, choiceOf(prefs.value ?? null))
  editing.value = true
  try {
    candidates.value = await send<StatMeta[]>({ type: 'recorder/list_statistic_ids', statistic_type: 'sum' })
  } catch (e) {
    toasts.push(tr('eg.list_failed', { error: why(e) }), 'error')
  }
}
// Before anything is chosen, look for meters so the page can say what it found, or that nothing
// in the home counts energy yet (and where to get something that does).
const looked = ref(false)
async function lookForMeters() {
  try {
    candidates.value = await send<StatMeta[]>({ type: 'recorder/list_statistic_ids', statistic_type: 'sum' })
    looked.value = true
  } catch {
    // The setup card says what to pick without the list.
  }
}
const meters = computed(() => candidates.value.filter((m) => ENERGY_UNITS.includes(unitOf(m)) || VOLUME_UNITS.includes(unitOf(m))))
const meterNames = computed(() =>
  meters.value
    .slice(0, 3)
    .map((m) => (hass.entities[m.statistic_id] ? entityName(hass.entities[m.statistic_id]!) : (m.name ?? m.statistic_id)))
    .join(', '),
)
const unitOf = (m: StatMeta) => m.statistics_unit_of_measurement ?? ''
const electric = computed(() => candidates.value.filter((m) => ENERGY_UNITS.includes(unitOf(m))))
const gasMeters = computed(() => candidates.value.filter((m) => ENERGY_UNITS.includes(unitOf(m)) || VOLUME_UNITS.includes(unitOf(m))))
const waterMeters = computed(() => candidates.value.filter((m) => VOLUME_UNITS.includes(unitOf(m))))
const sourceIds = computed(() => new Set([choice.gridIn, choice.gridOut, choice.solar, choice.batteryIn, choice.batteryOut].filter(Boolean)))
const deviceCandidates = computed(() => electric.value.filter((m) => !sourceIds.value.has(m.statistic_id)))

function toggleDevice(id: string, on: boolean) {
  choice.devices = on ? [...choice.devices, id] : choice.devices.filter((d) => d !== id)
}

const MODES: { mode: PriceMode; key: Key }[] = [
  { mode: 'fixed', key: 'eg.mode_fixed' },
  { mode: 'plan', key: 'eg.mode_plan' },
  { mode: 'entity', key: 'eg.mode_entity' },
]
const unitText = (id: string) => String(hass.entities[id]?.attributes.unit_of_measurement ?? '')
/** Sensors that give a price per kWh (or MWh, or Wh), or any monetary sensor. */
const priceEntities = computed(() =>
  Object.values(hass.entities)
    .filter((e) => e.entity_id.startsWith('sensor.') && (/\/\s*[kM]?Wh$/.test(unitText(e.entity_id)) || e.attributes.device_class === 'monetary'))
    .map((e) => e.entity_id)
    .sort(),
)
/** Sensors with an hourly forecast of energy in their `forecast` attribute. */
const forecastEntities = computed(() =>
  Object.values(hass.entities)
    .filter((e) => forecastHours(e.attributes.forecast).length > 0)
    .map((e) => e.entity_id)
    .sort(),
)
const showForecastPick = computed(() => forecastEntities.value.length > 0 || !!choice.forecast)
/** What's wrong with the prices before saving, if anything. */
function priceProblem(): string | null {
  for (const [mode, plan] of [[choice.importMode, choice.importPlan], [choice.exportMode, choice.exportPlan]] as const) {
    if (mode !== 'plan') continue
    const p = plan.map(periodProblem).find((x) => x)
    if (p) return tr(p)
  }
  if ((choice.importMode === 'entity' && !choice.importEntity) || (choice.exportMode === 'entity' && !choice.exportEntity)) return tr('eg.need_price_entity')
  return null
}

function save() {
  return busy.run('save', async () => {
    const problem = priceProblem()
    if (problem) {
      toasts.push(problem, 'error')
      return
    }
    try {
      const next = applyChoice(prefs.value ?? null, { ...choice, devices: choice.devices.filter((d) => !sourceIds.value.has(d)) })
      prefs.value = await send<EnergyPrefs>({ type: 'energy/save_prefs', ...next })
      editing.value = false
      toasts.push(tr('ed.saved'), 'success')
      void loadStats()
      void loadIssues()
      void loadRates()
    } catch (e) {
      toasts.push(tr('eg.save_failed', { error: why(e) }), 'error')
    }
  })
}

const meterFields = computed(() => [
  { key: 'gridIn' as const, label: tr('eg.m_grid_in'), options: electric.value },
  { key: 'gridOut' as const, label: tr('eg.m_grid_out'), options: electric.value },
  { key: 'solar' as const, label: tr('eg.m_solar'), options: electric.value },
  { key: 'batteryIn' as const, label: tr('eg.m_battery_in'), options: electric.value },
  { key: 'batteryOut' as const, label: tr('eg.m_battery_out'), options: electric.value },
  { key: 'gas' as const, label: tr('eg.gas'), options: gasMeters.value },
  { key: 'water' as const, label: tr('eg.water'), options: waterMeters.value },
])
</script>

<template>
  <div class="page energy">
    <header class="head">
      <div>
        <h1>{{ tr('nav.energy') }}<NewPip id="energy" /></h1>
        <p class="sub">{{ tr('eg.sub') }}</p>
      </div>
      <button v-if="prefs && !editing" type="button" class="btn" data-testid="energy-edit" @click="edit"><Icon name="sliders" :size="18" />{{ tr('eg.choose') }}</button>
    </header>

    <div v-if="unsupported" class="card unsupported">
      <Icon name="leaf" :size="28" />
      <div>
        <h2>{{ tr('eg.unsupported_h') }}</h2>
        <p>{{ tr('eg.unsupported') }}</p>
      </div>
    </div>

    <section v-else-if="editing || prefs === null" class="card setup" data-testid="energy-setup" :aria-label="tr('eg.choose')">
      <template v-if="!editing">
        <template v-if="looked && !meters.length">
          <h2>{{ tr('eg.none_h') }}<NewPip id="energy-start" /></h2>
          <p class="hint" data-testid="energy-none">{{ tr('eg.none_p') }}</p>
          <div class="row-btns">
            <RouterLink class="btn btn-primary" :to="{ path: '/plugins', query: { browse: '', q: 'energy' } }" data-testid="energy-find">{{ tr('eg.find_plugins') }}</RouterLink>
            <button type="button" class="btn" data-testid="energy-start" @click="edit">{{ tr('eg.choose') }}</button>
          </div>
        </template>
        <template v-else>
          <h2>{{ tr('eg.choose_h') }}<NewPip v-if="looked" id="energy-start" /></h2>
          <p v-if="looked" class="hint" data-testid="energy-found">{{ tr('eg.found', { count: meters.length, names: meterNames }) }}</p>
          <p v-else class="hint">
            <template v-for="(p, i) in slotted(tr('eg.choose_p'))" :key="i"><code v-if="p.slot">{{ p.slot }}</code><template v-else>{{ p.text }}</template></template>
          </p>
          <div><button type="button" class="btn btn-primary" data-testid="energy-start" @click="edit">{{ tr('eg.choose') }}</button></div>
        </template>
      </template>
      <template v-else>
        <h2>{{ tr('eg.meters') }}</h2>
        <p v-if="!candidates.length" class="hint">
          <template v-for="(p, i) in slotted(tr('eg.no_meters'))" :key="i"><code v-if="p.slot">{{ p.slot }}</code><template v-else>{{ p.text }}</template></template>
        </p>
        <div class="fields">
          <label v-for="f in meterFields" :key="f.key" class="field">
            <span>{{ f.label }}</span>
            <select v-model="choice[f.key]" class="input" :data-testid="`energy-meter-${f.key}`">
              <option value="">{{ tr('ce.none') }}</option>
              <option v-for="m in f.options" :key="m.statistic_id" :value="m.statistic_id">{{ name(m.statistic_id) }} ({{ unitOf(m) }})</option>
            </select>
          </label>
          <label v-if="showForecastPick" class="field">
            <span>{{ tr('eg.forecast') }}<NewPip id="energy-forecast" /></span>
            <select v-model="choice.forecast" class="input" data-testid="energy-forecast">
              <option value="">{{ tr('ce.none') }}</option>
              <option v-if="choice.forecast && !forecastEntities.includes(choice.forecast)" :value="choice.forecast">{{ name(choice.forecast) }}</option>
              <option v-for="id in forecastEntities" :key="id" :value="id">{{ name(id) }}</option>
            </select>
          </label>
        </div>
        <fieldset v-for="dir in (['import', 'export'] as const)" v-show="dir === 'import' || choice.gridOut" :key="dir" class="pricing" :data-testid="`energy-pricing-${dir}`">
          <legend>{{ tr(dir === 'import' ? 'eg.price_in' : 'eg.price_out') }}<NewPip v-if="dir === 'import'" id="energy-rates" /></legend>
          <div class="modes" role="radiogroup" :aria-label="tr(dir === 'import' ? 'eg.price_in' : 'eg.price_out')">
            <label v-for="m in MODES" :key="m.mode" class="check">
              <input v-model="choice[dir === 'import' ? 'importMode' : 'exportMode']" type="radio" :name="`energy-mode-${dir}`" :value="m.mode" :data-testid="`energy-${dir}-mode-${m.mode}`" />
              {{ tr(m.key) }}
            </label>
          </div>
          <RatePlanEditor
            v-if="choice[dir === 'import' ? 'importMode' : 'exportMode'] === 'plan'"
            v-model="choice[dir === 'import' ? 'importPlan' : 'exportPlan']"
            :testid="`energy-plan-${dir}`"
            :label="tr(dir === 'import' ? 'eg.price_in' : 'eg.price_out')"
          />
          <div class="fields">
            <label v-if="choice[dir === 'import' ? 'importMode' : 'exportMode'] === 'entity'" class="field">
              <span>{{ tr('eg.price_entity') }}</span>
              <select v-model="choice[dir === 'import' ? 'importEntity' : 'exportEntity']" class="input" :data-testid="`energy-${dir}-entity`">
                <option value="" disabled>{{ tr('eg.price_entity_pick') }}</option>
                <option v-for="id in priceEntities" :key="id" :value="id">{{ name(id) }} ({{ unitText(id) }})</option>
              </select>
              <small class="hint">{{ tr('eg.price_entity_hint') }}</small>
            </label>
            <label class="field">
              <span>{{ choice[dir === 'import' ? 'importMode' : 'exportMode'] === 'fixed' ? tr(dir === 'import' ? 'eg.price' : 'eg.price_back') : tr('eg.price_else') }}</span>
              <input
                v-model="choice[dir === 'import' ? 'price' : 'exportPrice']"
                class="input"
                type="number"
                min="0"
                step="0.001"
                inputmode="decimal"
                :placeholder="tr('cs.optional')"
                :data-testid="dir === 'import' ? 'energy-price' : 'energy-export-price'"
              />
            </label>
          </div>
        </fieldset>
        <fieldset v-if="deviceCandidates.length" class="devices-pick">
          <legend>{{ tr('eg.devices_pick') }}</legend>
          <label v-for="m in deviceCandidates" :key="m.statistic_id" class="check">
            <input type="checkbox" :checked="choice.devices.includes(m.statistic_id)" :data-testid="`energy-device-${m.statistic_id}`" @change="toggleDevice(m.statistic_id, ($event.target as HTMLInputElement).checked)" />
            {{ name(m.statistic_id) }}
          </label>
        </fieldset>
        <div class="actions">
          <button v-busy="busy.is('save')" type="button" class="btn btn-primary" data-testid="energy-save" @click="save">{{ tr('gen.save') }}</button>
          <button v-if="prefs" type="button" class="btn" :disabled="busy.is('save')" @click="editing = false">{{ tr('gen.cancel') }}</button>
        </div>
      </template>
    </section>

    <template v-else-if="prefs && sum">
      <div class="bar" role="group" :aria-label="tr('eg.period')">
        <div class="kinds">
          <button v-for="k in PERIOD_KINDS" :key="k" type="button" class="kind" :aria-pressed="kind === k" :data-testid="`energy-kind-${k}`" @click="pick(k)">
            {{ tr(KINDS[k]) }}
          </button>
        </div>
        <div class="nav">
          <button type="button" class="icon-btn" :aria-label="tr('eg.earlier')" data-testid="energy-prev" @click="start = shift(kind, start, -1)"><Icon name="prev" :size="18" /></button>
          <span class="title" data-testid="energy-title">{{ title }}</span>
          <button type="button" class="icon-btn" :aria-label="tr('eg.later')" :disabled="atNow" data-testid="energy-next" @click="start = shift(kind, start, 1)"><Icon name="next" :size="18" /></button>
          <button v-if="!atNow" type="button" class="btn btn-small" @click="pick(kind)">{{ tr('dr.now') }}</button>
        </div>
      </div>

      <ul v-if="issues.length" class="issues" data-testid="energy-issues">
        <li v-for="i in issues" :key="i.id + i.type"><Icon name="alert" :size="16" />{{ issueText(i) }}</li>
      </ul>

      <ul class="tiles" :aria-busy="loading">
        <li v-for="t in tiles" :key="t.key" class="etile" :data-testid="`energy-tile-${t.key}`">
          <span class="tlabel">{{ t.label }}</span>
          <span class="tvalue">{{ t.value }}<small v-if="t.unit">{{ t.unit }}</small></span>
          <span v-if="t.hint" class="thint">{{ t.hint }}</span>
        </li>
      </ul>

      <section v-if="rateLines.length" class="card rates" data-testid="energy-rates" :aria-label="tr('eg.rates')">
        <h2>{{ tr('eg.rates') }}<NewPip id="energy-rates" /></h2>
        <ul>
          <li v-for="l in rateLines" :key="l.k" :data-testid="`energy-rate-${l.k}`">
            <span class="rlabel">{{ l.label }}</span>
            <span class="rnow">{{ l.now.price == null ? tr('eg.rate_none') : perKwh(l.now.price) }}</span>
            <span class="rsrc">{{ rateSource(l.now) }}</span>
            <span v-if="l.now.next" class="rnext" :data-testid="`energy-rate-${l.k}-next`">{{ rateNext(l.now.next) }}</span>
          </li>
        </ul>
      </section>

      <section v-if="series.length && chart" class="card chart" data-testid="energy-chart" :aria-label="tr('eg.electricity')">
        <div class="chead">
          <h2>{{ tr('eg.electricity') }}</h2>
          <button type="button" class="btn btn-small" :aria-pressed="asTable" data-testid="energy-table-toggle" @click="asTable = !asTable">{{ asTable ? tr('eg.show_chart') : tr('eg.show_table') }}</button>
        </div>
        <ul class="legend">
          <li v-for="s in series" :key="s.key"><span class="swatch" :class="`c-${s.key}`"></span>{{ s.label }}</li>
          <li v-if="sum.has.gridOut"><span class="swatch c-out"></span>{{ tr('eg.to_grid') }}</li>
          <li v-if="hasForecast" data-testid="energy-forecast-legend"><span class="swatch-line"></span>{{ tr('eg.forecast_line') }}<NewPip id="energy-forecast" /></li>
          <li class="unit">kWh</li>
        </ul>
        <div v-if="!asTable" ref="plotEl" class="plot" @mouseleave="hover = null">
          <svg :viewBox="`0 0 ${chart.W} ${H}`" role="group" :aria-label="tr(kind === 'day' ? 'eg.by_hour' : kind === 'year' ? 'eg.by_month' : 'eg.by_day', { title })">
            <g class="grid" aria-hidden="true">
              <g v-for="t in chart.ticks" :key="t.y">
                <line :x1="LEFT" :x2="chart.W" :y1="t.y" :y2="t.y" />
                <text :x="LEFT - 6" :y="t.y + 4" text-anchor="end">{{ t.label }}</text>
              </g>
            </g>
            <g v-for="b in chart.bars" :key="b.i" class="col" :class="{ dim: hover != null && hover !== b.i }">
              <rect v-for="s in b.segs" :key="s.key" :class="`c-${s.key}`" :x="b.x" :y="s.y" :width="chart.bw" :height="s.h" rx="2" />
              <text v-if="b.i % chart.every === 0" class="xl" aria-hidden="true" :x="b.x + chart.bw / 2" :y="H - 6" text-anchor="middle">{{ b.label }}</text>
              <rect class="hit" :x="b.x - (b.band - chart.bw) / 2" :y="0" :width="b.band" :height="H" tabindex="0" role="img" :aria-label="b.label" @mouseenter="hover = b.i" @focus="hover = b.i" @blur="hover = null" />
            </g>
            <line class="zero" :x1="LEFT" :x2="chart.W" :y1="chart.zero" :y2="chart.zero" />
            <g v-if="hasForecast" class="fc" aria-hidden="true" data-testid="energy-forecast-line">
              <polyline v-for="(pts, i) in chart.fcLines" :key="i" :points="pts" />
              <circle v-for="d in chart.fcDots" :key="d.i" :cx="d.cx" :cy="d.cy" r="2.5" :class="{ dim: hover != null && hover !== d.i }" />
            </g>
          </svg>
          <div v-if="hovered" class="tip" :style="{ left: `${tipLeft}%` }" role="status" data-testid="energy-tip">
            <strong>{{ hovered.label }}</strong>
            <span>{{ tr('eg.tip_home', { v: amount(hovered.home) }) }}</span>
            <span v-if="sum.has.grid"><i class="swatch c-grid"></i>{{ tr('eg.tip_grid', { v: amount(hovered.gridIn) }) }}</span>
            <span v-if="sum.has.solar"><i class="swatch c-solar"></i>{{ tr('eg.tip_solar', { v: amount(hovered.solarUsed), of: amount(hovered.solar) }) }}</span>
            <span v-if="sum.has.battery"><i class="swatch c-battery"></i>{{ tr('eg.tip_battery', { v: amount(hovered.batteryOut) }) }}</span>
            <span v-if="sum.has.gridOut"><i class="swatch c-out"></i>{{ tr('eg.tip_out', { v: amount(hovered.gridOut) }) }}</span>
            <span v-if="fcBars && fcBars[hover!] != null"><i class="swatch-line"></i>{{ tr('eg.tip_forecast', { v: amount(fcBars[hover!]!) }) }}</span>
            <span v-if="cost && cost.slots[hover!] != null">{{ tr('eg.tip_cost', { v: money(cost.slots[hover!]!) }) }}</span>
          </div>
        </div>
        <div v-else class="table-wrap">
          <table data-testid="energy-table">
            <thead>
              <tr>
                <th scope="col">{{ kind === 'day' ? tr('eg.hour') : kind === 'year' ? tr('eg.k_month') : tr('eg.k_day') }}</th>
                <th scope="col">{{ tr('eg.home_used') }}</th>
                <th v-if="sum.has.grid" scope="col">{{ tr('eg.from_grid') }}</th>
                <th v-if="sum.has.gridOut" scope="col">{{ tr('eg.to_grid') }}</th>
                <th v-if="sum.has.solar" scope="col">{{ tr('eg.solar') }}</th>
                <th v-if="sum.has.battery" scope="col">{{ tr('eg.battery_io') }}</th>
                <th v-if="sum.has.gas" scope="col">{{ tr('eg.gas_unit', { unit: sum.gasUnit ?? '' }) }}</th>
                <th v-if="sum.has.water" scope="col">{{ tr('eg.water_unit', { unit: sum.waterUnit ?? '' }) }}</th>
                <th v-if="hasForecast" scope="col">{{ tr('eg.forecast_line') }}</th>
                <th v-if="cost" scope="col">{{ tr('eg.cost') }}</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="(b, i) in sum.bars" :key="b.start">
                <th scope="row">{{ b.label }}</th>
                <td>{{ amount(b.home) }}</td>
                <td v-if="sum.has.grid">{{ amount(b.gridIn) }}</td>
                <td v-if="sum.has.gridOut">{{ amount(b.gridOut) }}</td>
                <td v-if="sum.has.solar">{{ amount(b.solar) }}</td>
                <td v-if="sum.has.battery">{{ amount(b.batteryIn) }} / {{ amount(b.batteryOut) }}</td>
                <td v-if="sum.has.gas">{{ amount(b.gas) }}</td>
                <td v-if="sum.has.water">{{ amount(b.water) }}</td>
                <td v-if="hasForecast">{{ fcBars![i] == null ? '' : amount(fcBars![i]!) }}</td>
                <td v-if="cost">{{ cost.slots[i] == null ? '' : money(cost.slots[i]!) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <section v-if="sum.devices.length" class="card devices" data-testid="energy-devices" :aria-label="tr('pal.g_devices')">
        <h2>{{ tr('pal.g_devices') }}</h2>
        <ul>
          <li v-for="d in sum.devices" :key="d.id">
            <span class="dname">{{ d.name || name(d.id) }}</span>
            <span class="dbar"><span :style="{ width: `${(100 * d.kwh) / deviceMax}%` }"></span></span>
            <span class="dval">{{ amount(d.kwh) }} kWh</span>
          </li>
          <li v-if="sum.untracked > 0" class="untracked">
            <span class="dname">{{ tr('eg.everything_else') }}</span>
            <span class="dbar"><span :style="{ width: `${(100 * sum.untracked) / deviceMax}%` }"></span></span>
            <span class="dval">{{ amount(sum.untracked) }} kWh</span>
          </li>
        </ul>
      </section>

      <p v-if="!loading && !Object.keys(stats).length" class="hint none" data-testid="energy-empty">{{ tr('eg.empty') }}</p>
    </template>
  </div>
</template>

<style scoped>
.row-btns {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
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
  /* The forecast: the solar color, darker, as a dashed line over the bars. */
  --c-forecast: light-dark(#b26b00, #f5c04a);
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
.pricing {
  display: grid;
  gap: 10px;
  margin: 0;
  padding: 14px 0 0;
  border: 0;
  border-top: 1px solid var(--line);
  min-width: 0;
}
.pricing legend {
  font-weight: var(--weight-label);
  float: left;
  width: 100%;
  margin-bottom: 4px;
}
.modes {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 18px;
}
.rates ul {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
}
.rates li {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 4px 12px;
}
.rlabel {
  min-width: 6rem;
  color: var(--ink-muted);
}
.rnow {
  font-family: var(--font-num, var(--font-display));
  font-size: var(--t-l);
  font-variant-numeric: tabular-nums;
}
.rsrc {
  font-weight: var(--weight-label);
}
.rnext {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.swatch-line {
  display: inline-block;
  width: 14px;
  height: 0;
  border-top: 2px dashed var(--c-forecast);
}
.fc polyline {
  fill: none;
  stroke: var(--c-forecast);
  stroke-width: 2;
  stroke-dasharray: 5 4;
}
.fc circle {
  fill: var(--c-forecast);
  transition: opacity 0.15s var(--ease-out);
}
.fc circle.dim {
  opacity: 0.45;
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
  font-weight: var(--weight-label);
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
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: 1px solid var(--line);
}
.kind {
  min-height: 36px;
  padding: 0 16px;
  border-radius: var(--radius-pill);
  background: none;
  border: 0;
  color: var(--ink-muted);
}
.kind[aria-pressed='true'] {
  background: var(--selection-soft);
  color: var(--ink);
  font-weight: var(--weight-label);
}
.nav {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}
.nav .title {
  font-weight: var(--weight-label);
  min-width: 14ch;
  text-align: center;
}
.icon-btn {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: var(--radius-dot);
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
  grid-template-columns: repeat(auto-fit, minmax(min(10rem, 100%), 1fr));
  gap: 10px;
}
.etile {
  display: grid;
  align-content: start;
  gap: 2px;
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--surface);
  border: var(--outline);
  min-width: 0;
  overflow-wrap: anywhere;
}
.tlabel,
.thint {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.tvalue {
  font-family: var(--font-num, var(--font-display));
  font-size: var(--t-2xl);
  font-variant-numeric: tabular-nums;
}
@media (max-width: 520px) {
  .tvalue {
    font-size: var(--t-xl);
  }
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
  /* A fixed value column, so every bar starts and ends at the same place. */
  grid-template-columns: minmax(8ch, 14rem) 1fr 11ch;
  align-items: center;
  gap: 12px;
}
@media (max-width: 560px) {
  /* Name and amount on one line, the bar under them at full width. */
  .devices li {
    grid-template-columns: 1fr auto;
    gap: 4px 12px;
  }
  .devices li .dbar {
    grid-column: 1 / -1;
    grid-row: 2;
  }
}
.dbar {
  height: 10px;
  border-radius: var(--radius-pill);
  background: var(--line);
  overflow: hidden;
}
.dbar span {
  display: block;
  height: 100%;
  border-radius: var(--radius-pill);
  background: var(--c-grid);
}
.untracked .dbar span {
  background: var(--ink-faint, var(--ink-muted));
}
.dval {
  text-align: right;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.none {
  text-align: center;
}
</style>
