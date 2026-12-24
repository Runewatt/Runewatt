import { afterEach, describe, expect, it } from 'vitest'
import { createApp, h, nextTick, ref, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import EnergyView from '@/views/EnergyView.vue'
import RatePlanEditor from '@/components/energy/RatePlanEditor.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { applyChoice, choiceOf, forecastDay, forecastFor, forecastHours, newPeriod, periodProblem, type EnergyPrefs, type RatePeriod } from './model'
import { periodAt } from './mock'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})
const q = <T extends Element = HTMLElement>(sel: string, root: ParentNode = document) => root.querySelector<T>(sel)
const all = <T extends Element = HTMLElement>(sel: string, root: ParentNode = document) => [...root.querySelectorAll<T>(sel)]
/** Type into a field, then let the page catch up, as a person would before the next one. */
async function type(el: HTMLInputElement | HTMLSelectElement, v: string, ev = 'input') {
  el.value = v
  el.dispatchEvent(new Event(ev))
  await nextTick()
}

const peak: RatePeriod = { name: 'Peak', days: ['mon', 'tue', 'wed', 'thu', 'fri'], start: '16:00', end: '20:00', price: 0.32, months: [], from_kwh: null }

describe('rate plans in the settings', () => {
  // Settings as Home Assistant keeps them: nothing of Runewatt's own.
  const old: EnergyPrefs = {
    energy_sources: [
      { type: 'grid', flow_from: [{ stat_energy_from: 'sensor.in', entity_energy_price: null, number_energy_price: 0.2 }], flow_to: [{ stat_energy_to: 'sensor.out', number_energy_price: 0.05 }] },
    ],
    device_consumption: [],
  }

  it('reads old settings as fixed prices and no forecast', () => {
    const c = choiceOf(old)
    expect(c).toMatchObject({ price: '0.2', importMode: 'fixed', importPlan: [], exportPrice: '0.05', exportMode: 'fixed', forecast: '' })
    const next = applyChoice(old, c)
    expect(next.energy_sources).toEqual([{ ...old.energy_sources[0], cost_adjustment_day: 0, flow_to: [{ stat_energy_to: 'sensor.out', number_energy_price: 0.05, entity_energy_price: null }] }])
    expect(next.rate_plans).toEqual({ import: [], export: [] })
    expect(next.solar_forecast_entities).toEqual([])
  })

  it('saves a plan, a price sensor or a forecast, keeping the fixed price for other hours', () => {
    const c = choiceOf(old)
    const planned = applyChoice(old, { ...c, importMode: 'plan', importPlan: [peak], forecast: 'sensor.forecast' })
    expect(planned.rate_plans!.import).toEqual([peak])
    expect(planned.energy_sources[0]!.flow_from![0]).toMatchObject({ number_energy_price: 0.2, entity_energy_price: null })
    expect(planned.solar_forecast_entities).toEqual(['sensor.forecast'])
    expect(choiceOf(planned)).toMatchObject({ importMode: 'plan', forecast: 'sensor.forecast' })

    // A plan kept while another mode is chosen isn't saved.
    const sensed = applyChoice(planned, { ...choiceOf(planned), importMode: 'entity', importEntity: 'sensor.price', exportMode: 'entity', exportEntity: 'sensor.feed_in' })
    expect(sensed.rate_plans!.import).toEqual([])
    expect(sensed.energy_sources[0]!.flow_from![0]!.entity_energy_price).toBe('sensor.price')
    expect(sensed.energy_sources[0]!.flow_to![0]!.entity_energy_price).toBe('sensor.feed_in')
    expect(choiceOf(sensed)).toMatchObject({ importMode: 'entity', importEntity: 'sensor.price', exportMode: 'entity' })
  })

  it('says what a period is missing', () => {
    expect(periodProblem(peak)).toBeNull()
    expect(periodProblem(newPeriod())).toBe('eg.rp_need_name')
    expect(periodProblem({ ...peak, days: [] })).toBe('eg.rp_need_days')
    expect(periodProblem({ ...peak, end: '' })).toBe('eg.rp_need_time')
    expect(periodProblem({ ...peak, price: null })).toBe('eg.rp_need_price')
  })

  it('looks up periods past midnight and by season, as the server does', () => {
    const night: RatePeriod = { ...peak, name: 'Night', days: ['fri'], start: '22:00', end: '06:00', price: 0.1 }
    const summer: RatePeriod = { ...peak, name: 'Summer peak', months: [6, 7, 8], price: 0.4 }
    const plan = [peak, night, summer]
    // Friday 17 July 2026, 17:00: the summer peak is narrower than the all-year one.
    expect(periodAt(plan, new Date(2026, 6, 17, 17))?.name).toBe('Summer peak')
    expect(periodAt(plan, new Date(2026, 11, 18, 17))?.name).toBe('Peak')
    // Friday night runs into Saturday morning.
    expect(periodAt(plan, new Date(2026, 11, 19, 3))?.name).toBe('Night')
    expect(periodAt(plan, new Date(2026, 11, 19, 6))).toBeNull()
    expect(periodAt(plan, new Date(2026, 11, 18, 20))).toBeNull()
  })

  it('splits a forecast into the bars shown', () => {
    const at = (h: number) => new Date(2026, 11, 16, h).toISOString()
    const hours = forecastHours([{ datetime: at(9), energy: 0.5 }, { datetime: at(10), energy: 1.5 }, { datetime: 'soon', energy: 9 }, { datetime: at(33), energy: 2 }])
    expect(hours).toHaveLength(3)
    const bars = [9, 10, 11].map((h) => ({ start: new Date(2026, 11, 16, h).getTime(), end: new Date(2026, 11, 16, h + 1).getTime() }))
    expect(forecastFor(bars as never, hours)).toEqual([0.5, 1.5, null])
    expect(forecastDay(hours, new Date(2026, 11, 16, 12))).toBe(2)
    expect(forecastDay(hours, new Date(2026, 11, 17))).toBe(2)
    expect(forecastDay(hours, new Date(2026, 11, 18))).toBeNull()
    expect(forecastHours({ not: 'a list' })).toEqual([])
  })
})

describe('the rate plan editor', () => {
  function mountEditor(start: RatePeriod[] = []) {
    const plan = ref<RatePeriod[]>(start)
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({
      setup: () => () => h(RatePlanEditor, { modelValue: plan.value, testid: 'plan', label: 'Bought', 'onUpdate:modelValue': (v: RatePeriod[]) => (plan.value = v) }),
    })
    app.mount(el)
    return plan
  }

  it('adds, fills in and removes periods', async () => {
    const plan = mountEditor()
    expect(q('[data-testid="plan-empty"]')).not.toBeNull()
    q<HTMLButtonElement>('[data-testid="plan-add"]')!.click()
    await nextTick()
    expect(plan.value).toHaveLength(1)
    const p = q('[data-testid="plan-0"]')!
    // A new period is every day, overnight, and needs a name and a price.
    expect(all('[data-testid^="rp-day-"][aria-pressed="true"]', p)).toHaveLength(7)
    expect(q('[data-testid="rp-overnight"]', p)).not.toBeNull()
    expect(q('[data-testid="rp-problem"]', p)!.textContent).toBe('Give each period a name.')

    await type(q<HTMLInputElement>('[data-testid="rp-name"]', p)!, 'Peak')
    await type(q<HTMLInputElement>('[data-testid="rp-start"]', p)!, '16:00', 'change')
    await type(q<HTMLInputElement>('[data-testid="rp-end"]', p)!, '20:00', 'change')
    await type(q<HTMLInputElement>('[data-testid="rp-price"]', p)!, '0.32')
    await nextTick()
    for (const d of ['sat', 'sun']) {
      q<HTMLButtonElement>(`[data-testid="rp-day-${d}"]`, p)!.click()
      await nextTick()
    }
    expect(plan.value[0]).toEqual(peak)
    expect(q('[data-testid="rp-problem"]', p)).toBeNull()
    expect(q('[data-testid="rp-overnight"]', p)).toBeNull()

    // A season: ticked, it starts as this month; months toggle, and the last one stays.
    q<HTMLInputElement>('[data-testid="rp-seasons"]', p)!.click()
    await nextTick()
    const month = new Date().getMonth() + 1
    expect(plan.value[0]!.months).toEqual([month])
    const other = month === 7 ? 8 : 7
    q<HTMLButtonElement>(`[data-testid="rp-month-${other}"]`, p)!.click()
    await nextTick()
    expect(plan.value[0]!.months).toEqual([month, other].sort((a, b) => a - b))
    q<HTMLButtonElement>(`[data-testid="rp-month-${other}"]`, p)!.click()
    await nextTick()
    q<HTMLButtonElement>(`[data-testid="rp-month-${month}"]`, p)!.click()
    await nextTick()
    expect(plan.value[0]!.months).toEqual([month])
    q<HTMLInputElement>('[data-testid="rp-seasons"]', p)!.click()
    await nextTick()
    expect(plan.value[0]!.months).toEqual([])

    // A tier.
    q<HTMLInputElement>('[data-testid="rp-tier"]', p)!.click()
    await nextTick()
    await type(q<HTMLInputElement>('[data-testid="rp-from-kwh"]', p)!, '300')
    await nextTick()
    expect(plan.value[0]!.from_kwh).toBe(300)

    q<HTMLButtonElement>('[data-testid="plan-add"]')!.click()
    await nextTick()
    expect(plan.value).toHaveLength(2)
    q<HTMLButtonElement>('[data-testid="rp-remove"]', q('[data-testid="plan-0"]')!)!.click()
    await nextTick()
    expect(plan.value.map((x) => x.name)).toEqual([''])
  })
})

async function mount(before?: (hass: ReturnType<typeof useHass>) => Promise<unknown> | void) {
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/energy', component: EnergyView }] })
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp({ template: '<RouterView />' })
  app.use(createPinia())
  app.use(router)
  const hass = useHass()
  await hass.connectDemo()
  await before?.(hass)
  await router.push('/energy')
  app.mount(el)
  await router.isReady()
  return { el, hass }
}

describe('the energy page with rates and a forecast', () => {
  it('shows the rate now, its next change, the cost at those rates and the forecast', async () => {
    await mount()
    await until(() => !!q('[data-testid="energy-rate-import"]'))
    const buy = q('[data-testid="energy-rate-import"]')!.textContent!
    expect(buy).toMatch(/Buying/)
    expect(buy).toMatch(/\/kWh/)
    expect(q('[data-testid="energy-rate-import-next"]')!.textContent).toMatch(/^Then /)
    // Selling back at one price: no next change.
    expect(q('[data-testid="energy-rate-export"]')!.textContent).toContain('Fixed price')
    expect(q('[data-testid="energy-rate-export-next"]')).toBeNull()

    await until(() => !!q('[data-testid="energy-tile-forecast"]'))
    expect(q('[data-testid="energy-tile-forecast"]')!.textContent).toMatch(/Solar forecast today.*kWh.*tomorrow/)
    expect(q('[data-testid="energy-forecast-legend"]')).not.toBeNull()
    expect(q('[data-testid="energy-forecast-line"] circle')).not.toBeNull()
    await until(() => !!q('[data-testid="energy-tile-cost"]'))

    q<HTMLButtonElement>('[data-testid="energy-table-toggle"]')!.click()
    await until(() => !!q('[data-testid="energy-table"]'))
    const heads = () => all('[data-testid="energy-table"] thead th').map((x) => x.textContent)
    expect(heads()).toContain('Forecast')
    // The cost tile starts from the fixed price; the column waits for the server's hourly costs.
    await until(() => heads().includes('Cost'))
  })

  it('edits the plan and saves it beside the meters', async () => {
    const { hass } = await mount()
    await until(() => !!q('[data-testid="energy-edit"]'))
    q<HTMLButtonElement>('[data-testid="energy-edit"]')!.click()
    await until(() => !!q('[data-testid="energy-plan-import"]'))
    // The demo plan is open: night and weekday evenings.
    expect(all('[data-testid^="energy-plan-import-"] [data-testid="rp-name"]').map((x) => (x as HTMLInputElement).value)).toEqual(['Night', 'Peak'])
    expect(q<HTMLSelectElement>('[data-testid="energy-forecast"]')!.value).toBe('sensor.solar_forecast_energy_today')

    // A summer peak, half finished: saving says what's missing.
    q<HTMLButtonElement>('[data-testid="energy-plan-import-add"]')!.click()
    await nextTick()
    q<HTMLButtonElement>('[data-testid="energy-save"]')!.click()
    await until(() => useToasts().items.some((t) => t.message === 'Give each period a name.'))
    const p = q('[data-testid="energy-plan-import-2"]')!
    await type(q<HTMLInputElement>('[data-testid="rp-name"]', p)!, 'Summer')
    await type(q<HTMLInputElement>('[data-testid="rp-price"]', p)!, '0.4')
    await nextTick()
    q<HTMLButtonElement>('[data-testid="energy-save"]')!.click()
    await until(() => !!q('[data-testid="energy-chart"]'))
    const saved = await hass.conn!.sendMessagePromise<EnergyPrefs>({ type: 'energy/get_prefs' })
    expect(saved.rate_plans!.import.map((x) => x.name)).toEqual(['Night', 'Peak', 'Summer'])
    expect(saved.energy_sources[0]!.flow_from![0]!.number_energy_price).toBe(0.18)

    // A price sensor instead: the plan goes, the sensor must be chosen.
    q<HTMLButtonElement>('[data-testid="energy-edit"]')!.click()
    await until(() => !!q('[data-testid="energy-import-mode-entity"]'))
    q<HTMLInputElement>('[data-testid="energy-import-mode-entity"]')!.click()
    await until(() => !!q('[data-testid="energy-import-entity"]'))
    expect(q('[data-testid="energy-plan-import"]')).toBeNull()
    q<HTMLButtonElement>('[data-testid="energy-save"]')!.click()
    await until(() => useToasts().items.some((t) => t.message.startsWith('Choose the sensor that gives the price')))
    q<HTMLInputElement>('[data-testid="energy-import-mode-fixed"]')!.click()
    await nextTick()
    q<HTMLButtonElement>('[data-testid="energy-save"]')!.click()
    await until(() => !!q('[data-testid="energy-chart"]'))
    const fixed = await hass.conn!.sendMessagePromise<EnergyPrefs>({ type: 'energy/get_prefs' })
    expect(fixed.rate_plans!.import).toEqual([])
    await until(() => q('[data-testid="energy-rate-import"]')?.textContent?.includes('Fixed price') === true)
  })

  it('works with a server that has neither rate plans nor its own cost', async () => {
    // As Home Assistant answers: its settings shape, and no runewatt/energy/* commands.
    await mount((h) => {
      const c = h.conn!
      const send = c.sendMessagePromise.bind(c)
      c.sendMessagePromise = (async (msg: { type: string }) => {
        if (msg.type.startsWith('runewatt/energy/')) throw Object.assign(new Error('Unknown command'), { code: 'unknown_command' })
        const v = await send(msg)
        if (msg.type === 'energy/get_prefs') {
          const { rate_plans: _r, solar_forecast_entities: _s, ...rest } = v as EnergyPrefs
          return rest
        }
        return v
      }) as typeof c.sendMessagePromise
    })
    await until(() => !!q('[data-testid="energy-tile-cost"]'))
    // Fixed prices, worked out here.
    expect(q('[data-testid="energy-tile-cost"]')!.textContent).toMatch(/\d/)
    expect(q('[data-testid="energy-rates"]')).toBeNull()
    expect(q('[data-testid="energy-tile-forecast"]')).toBeNull()
  })
})
