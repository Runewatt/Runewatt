import { afterEach, describe, expect, it } from 'vitest'
import { createApp, type App } from 'vue'
import { createPinia } from 'pinia'
import { createMemoryHistory, createRouter } from 'vue-router'
import EnergyView from '@/views/EnergyView.vue'
import { useHass } from '@/stores/hass'
import { applyChoice, choiceOf, periodStart, shift, slots, summarize, toKwh, type EnergyPrefs } from './model'
import { DEMO_ENERGY_PREFS } from './mock'

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms))
async function until(cond: () => boolean, ms = 10_000) {
  const end = Date.now() + ms
  while (!cond()) {
    if (Date.now() > end) throw new Error('timed out')
    await wait(20)
  }
}

describe('energy figures', () => {
  const prefs: EnergyPrefs = {
    energy_sources: [
      { type: 'grid', flow_from: [{ stat_energy_from: 'sensor.in', number_energy_price: 0.2 }], flow_to: [{ stat_energy_to: 'sensor.out', number_energy_price: 0.05 }] },
      { type: 'solar', stat_energy_from: 'sensor.sun' },
      { type: 'water', stat_energy_from: 'sensor.water' },
    ],
    device_consumption: [{ stat_consumption: 'sensor.dw' }],
  }
  const meta = {
    'sensor.in': { statistic_id: 'sensor.in', statistics_unit_of_measurement: 'kWh', unit_class: 'energy', has_mean: false, has_sum: true },
    'sensor.out': { statistic_id: 'sensor.out', statistics_unit_of_measurement: 'Wh', unit_class: 'energy', has_mean: false, has_sum: true },
    'sensor.sun': { statistic_id: 'sensor.sun', statistics_unit_of_measurement: 'kWh', unit_class: 'energy', has_mean: false, has_sum: true },
    'sensor.water': { statistic_id: 'sensor.water', statistics_unit_of_measurement: 'L', unit_class: 'volume', has_mean: false, has_sum: true },
    'sensor.dw': { statistic_id: 'sensor.dw', statistics_unit_of_measurement: 'kWh', unit_class: 'energy', has_mean: false, has_sum: true },
  }

  it('works out what the home used, from where, and what it cost', () => {
    const day = periodStart('day', new Date(2026, 10, 28, 15))
    const h = (n: number) => day.getTime() + n * 3.6e6
    const row = (n: number, change: number) => ({ start: h(n), end: h(n + 1), change })
    const stats = {
      'sensor.in': [row(8, 1), row(12, 0)],
      'sensor.out': [row(12, 1500)], // Wh
      'sensor.sun': [row(12, 3)],
      'sensor.water': [row(7, 120)],
      'sensor.dw': [row(12, 0.5)],
    }
    const s = summarize(prefs, meta, stats, 'day', day)
    expect(s.bars).toHaveLength(24)
    expect(s.bars[12]!.gridOut).toBeCloseTo(1.5)
    expect(s.bars[12]!.home).toBeCloseTo(1.5) // 3 from the sun, 1.5 back
    expect(s.bars[12]!.solarUsed).toBeCloseTo(1.5)
    expect(s.total.home).toBeCloseTo(2.5)
    expect(s.selfSufficiency).toBeCloseTo(0.6)
    expect(s.cost).toBeCloseTo(1 * 0.2 - 1.5 * 0.05)
    expect(s.total.water).toBe(120)
    expect(s.waterUnit).toBe('L')
    expect(s.devices[0]).toMatchObject({ id: 'sensor.dw', kwh: 0.5 })
    expect(s.untracked).toBeCloseTo(2)
  })

  it('splits periods into hours, days and months, weeks from Monday', () => {
    const sat = new Date(2026, 10, 28, 15)
    expect(periodStart('week', sat).getDay()).toBe(1)
    expect(slots('week', periodStart('week', sat))).toHaveLength(7)
    expect(slots('month', periodStart('month', sat))).toHaveLength(30)
    expect(slots('year', periodStart('year', sat))).toHaveLength(12)
    expect(shift('month', periodStart('month', sat), 1).getMonth()).toBe(11)
    expect(toKwh(1500, 'Wh')).toBe(1.5)
    expect(toKwh(3.6, 'MJ')).toBeCloseTo(1)
  })

  it('edits the first meters and keeps the rest', () => {
    const p: EnergyPrefs = {
      energy_sources: [...prefs.energy_sources, { type: 'solar', stat_energy_from: 'sensor.sun2' }],
      device_consumption: [{ stat_consumption: 'sensor.dw', name: 'Dishes' }],
    }
    const c = choiceOf(p)
    expect(c).toMatchObject({ gridIn: 'sensor.in', gridOut: 'sensor.out', price: '0.2', solar: 'sensor.sun', water: 'sensor.water' })
    const next = applyChoice(p, { ...c, solar: 'sensor.roof', price: '', devices: ['sensor.dw', 'sensor.ev'] })
    expect(next.energy_sources.filter((s) => s.type === 'solar').map((s) => s.stat_energy_from)).toEqual(['sensor.roof', 'sensor.sun2'])
    expect(next.energy_sources[0]!.flow_from![0]!.number_energy_price).toBeNull()
    expect(next.device_consumption).toEqual([{ stat_consumption: 'sensor.dw', name: 'Dishes' }, { stat_consumption: 'sensor.ev' }])
  })
})

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

async function mount(before?: (hass: ReturnType<typeof useHass>) => Promise<unknown>) {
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

const q = <T extends Element = HTMLElement>(sel: string) => document.querySelector<T>(sel)

describe('energy page', () => {
  it('shows the demo house by day, then by month and as a table', async () => {
    const { el } = await mount()
    await until(() => !!q('[data-testid="energy-tile-water"] .tvalue')?.textContent?.endsWith('L'))
    expect(q('[data-testid="energy-chart"]')).not.toBeNull()
    expect(q('[data-testid="energy-tile-home"]')).not.toBeNull()
    expect(q('[data-testid="energy-tile-solar"]')).not.toBeNull()
    expect(q('[data-testid="energy-tile-cost"]')).not.toBeNull()
    expect(q('[data-testid="energy-devices"]')!.textContent).toContain('Heat pump energy')
    expect(q<HTMLButtonElement>('[data-testid="energy-next"]')!.disabled).toBe(true)

    q<HTMLButtonElement>('[data-testid="energy-prev"]')!.click()
    await until(() => !q<HTMLButtonElement>('[data-testid="energy-next"]')!.disabled)
    q<HTMLButtonElement>('[data-testid="energy-kind-month"]')!.click()
    q<HTMLButtonElement>('[data-testid="energy-table-toggle"]')!.click()
    await until(() => !!q('[data-testid="energy-table"]'))
    const days = new Date(new Date().getFullYear(), new Date().getMonth() + 1, 0).getDate()
    expect(el.querySelectorAll('[data-testid="energy-table"] tbody tr')).toHaveLength(days)
  })

  it('says when nothing counts energy yet and where to find something that does, or what it found', async () => {
    // Nothing chosen, and (first) no meters at all.
    let meters = false
    const fresh = async (h: ReturnType<typeof useHass>) => {
      const c = h.conn!
      const send = c.sendMessagePromise.bind(c)
      c.sendMessagePromise = (async (msg: { type: string }) => {
        if (msg.type === 'energy/get_prefs') throw Object.assign(new Error('No prefs'), { code: 'not_found' })
        if (msg.type === 'recorder/list_statistic_ids' && !meters) return []
        return send(msg)
      }) as typeof c.sendMessagePromise
    }
    await mount(fresh)
    await until(() => !!q('[data-testid="energy-none"]'))
    expect(q('[data-testid="energy-find"]')!.getAttribute('href')).toBe('/plugins?browse=&q=energy')
    expect(q('[data-testid="energy-found"]')).toBeNull()
    app!.unmount()
    app = null
    document.body.innerHTML = ''

    meters = true
    await mount(fresh)
    await until(() => !!q('[data-testid="energy-found"]'))
    expect(q('[data-testid="energy-found"]')!.textContent).toMatch(/^Runewatt found \d+ meters, like .+, .+, .+\. Choose/)
    expect(q('[data-testid="energy-none"]')).toBeNull()
  })

  it('chooses meters from scratch', async () => {
    // Nothing chosen yet.
    const { hass } = await mount((h) => h.conn!.sendMessagePromise({ type: 'energy/save_prefs', energy_sources: [], device_consumption: [] }))
    await until(() => !!q('[data-testid="energy-empty"]') || !!q('[data-testid="energy-setup"]'))
    if (!q('[data-testid="energy-setup"]')) q<HTMLButtonElement>('[data-testid="energy-edit"]')!.click()
    await until(() => !!q('[data-testid="energy-meter-gridIn"]'))
    await until(() => q<HTMLSelectElement>('[data-testid="energy-meter-gridIn"]')!.options.length > 1)
    const pick = (sel: string, v: string) => {
      const s = q<HTMLSelectElement>(sel)!
      s.value = v
      s.dispatchEvent(new Event('change'))
    }
    pick('[data-testid="energy-meter-gridIn"]', 'sensor.grid_energy_in')
    pick('[data-testid="energy-meter-water"]', 'sensor.water_meter')
    // Water meters measure volume, not energy.
    const water = [...q<HTMLSelectElement>('[data-testid="energy-meter-water"]')!.options].map((o) => o.value)
    expect(water).toContain('sensor.water_meter')
    expect(water).not.toContain('sensor.grid_energy_in')
    await until(() => !!q('[data-testid="energy-device-sensor.dishwasher_energy"]'))
    expect(q('[data-testid="energy-device-sensor.grid_energy_in"]')).toBeNull()
    q<HTMLInputElement>('[data-testid="energy-device-sensor.dishwasher_energy"]')!.click()
    q<HTMLButtonElement>('[data-testid="energy-save"]')!.click()
    await until(() => !!q('[data-testid="energy-chart"]'))
    const saved = await hass.conn!.sendMessagePromise<EnergyPrefs>({ type: 'energy/get_prefs' })
    expect(saved.energy_sources.map((s) => s.type)).toEqual(['grid', 'water'])
    expect(saved.device_consumption).toEqual([{ stat_consumption: 'sensor.dishwasher_energy' }])
    expect(q('[data-testid="energy-tile-solar"]')).toBeNull()
  })

  it('keeps the demo settings in Home Assistant\'s shape', () => {
    expect(DEMO_ENERGY_PREFS.energy_sources[0]!.flow_from![0]!.stat_energy_from).toBe('sensor.grid_energy_in')
  })
})
