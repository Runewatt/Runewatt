import { afterEach, describe, expect, it } from 'vitest'
import { createApp, h, type App } from 'vue'
import Sparkline from '@/components/Sparkline.vue'
import ChartTable from '@/components/ChartTable.vue'
import { chartSummary, reading, seriesSummary, tableRows } from './chartText'

const H = 3600_000
const at = (hour: number) => new Date(2026, 11, 6, hour).getTime()

describe('a chart in words', () => {
  it('says the latest reading, the low and the high, and since when', () => {
    const pts = [{ t: at(8), v: 19.84 }, { t: at(12), v: 22.1 }, { t: at(16), v: 21.4 }]
    expect(seriesSummary(pts, '°C')).toMatch(/^Now 21\.4 °C, low 19\.8 °C, high 22\.1 °C, since 8:00/)
    expect(seriesSummary([], '°C')).toBe('')
    expect(reading(38, '%')).toBe('38%')
  })

  it('names each line of a chart with several', () => {
    const s = chartSummary([
      { name: 'Kitchen', unit: '°C', points: [{ t: at(8), v: 20 }] },
      { name: 'Empty', unit: '°C', points: [] },
      { name: 'Hall', unit: '°C', points: [{ t: at(8), v: 18 }] },
    ])
    expect(s).toMatch(/^Kitchen: Now 20\.0 °C.*\. Hall: Now 18\.0 °C/)
    expect(s).not.toContain('Empty')
  })
})

describe('a chart as a table', () => {
  it('averages each period, with a gap where a line has no reading', () => {
    const rows = tableRows(
      [
        { name: 'A', unit: '', points: [{ t: at(2), v: 1 }, { t: at(2) + H / 2, v: 3 }, { t: at(3), v: 5 }] },
        { name: 'B', unit: '', points: [{ t: at(3), v: 10 }] },
      ],
      at(0),
      at(4),
      4,
    )
    // Periods before the first reading are left out.
    expect(rows.map((r) => r.values)).toEqual([[2, null], [5, 10]])
    expect(rows[0]!.label).toMatch(/2:00/)
  })

  it('counts a reading at the very end in the last period', () => {
    const rows = tableRows([{ name: 'A', unit: '', points: [{ t: at(4), v: 7 }] }], at(0), at(4), 4)
    expect(rows.map((r) => r.values)).toEqual([[7]])
  })
})

describe('chart components', () => {
  let app: App | null = null
  afterEach(() => {
    app?.unmount()
    app = null
    document.body.innerHTML = ''
  })
  function mount(c: () => ReturnType<typeof h>) {
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ render: c })
    app.mount(el)
    return el
  }

  it('a sparkline is an image that says its readings', () => {
    const el = mount(() => h(Sparkline, { points: [{ t: at(8), v: 4 }, { t: at(9), v: 6 }], unit: 'W', label: 'Last 24 hours' }))
    const svg = el.querySelector('svg')!
    expect(svg.getAttribute('role')).toBe('img')
    expect(svg.getAttribute('aria-label')).toMatch(/^Last 24 hours: Now 6 W, low 4 W, high 6 W/)
  })

  it('shows the readings as a table, or keeps one for screen readers', async () => {
    const series = [{ name: 'Power', unit: 'W', points: [{ t: at(1), v: 100 }, { t: at(3), v: 300 }] }]
    let el = mount(() => h(ChartTable, { series, from: at(0), to: at(4), rows: 4, caption: 'Average for each hour' }))
    expect(el.querySelector('summary')?.textContent).toBe('Show as table')
    expect([...el.querySelectorAll('thead th')].map((x) => x.textContent)).toEqual(['Time', 'Power'])
    expect([...el.querySelectorAll('tbody td')].map((x) => x.textContent)).toEqual(['100 W', '—', '300 W'])
    app!.unmount()
    el = mount(() => h(ChartTable, { series, from: at(0), to: at(4), rows: 4, caption: 'Averages', hidden: true }))
    expect(el.querySelector('details')).toBeNull()
    expect(el.querySelector('.chart-table')?.classList.contains('visually-hidden')).toBe(true)
    expect(el.querySelector('caption')?.textContent).toBe('Averages')
  })
})

describe('every drawing is labeled or hidden', () => {
  const files = import.meta.glob(['../**/*.vue', '!../dev/**'], { eager: true, query: '?raw', import: 'default' }) as Record<string, string>

  it('has no svg a screen reader would find without a name', () => {
    // A chart or picture says what it shows (role="img" and a label); an icon or decoration is hidden.
    const bad: string[] = []
    for (const [path, src] of Object.entries(files)) {
      for (const m of src.matchAll(/<svg\b[^>]*>/g)) {
        const tag = m[0]
        const hidden = /\baria-hidden\b/.test(tag)
        // A drawing holding a control (the climate dial) is a named group.
        const named = /\brole="(img|group)"/.test(tag) && /\s:?aria-label(ledby)?=/.test(tag)
        if (!hidden && !named) bad.push(`${path}:${src.slice(0, m.index).split('\n').length}`)
      }
    }
    expect(Object.keys(files).length).toBeGreaterThan(100)
    expect(bad).toEqual([])
  })
})
