import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createRouter, createMemoryHistory } from 'vue-router'
import HealthView from './HealthView.vue'
import { useHass } from '@/stores/hass'
import { bytes, concerns, duration, type HealthReport } from '@/utils/health'

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})
const settle = async () => {
  for (let i = 0; i < 6; i++) await nextTick()
}
const NOW = Date.parse('2026-12-14T12:00:00Z')
function healthy(): HealthReport {
  return {
    version: '0.9.6', started_at: '2026-12-13T12:00:00Z', uptime_secs: 86_400 + 7200, now: new Date(NOW).toISOString(), time_zone: 'UTC', clock_synced: true,
    databases: [{ name: 'history.db', bytes: 5 * 1048576 }],
    disk: { mount: '/config', available: 40 * 1024 ** 3, total: 64 * 1024 ** 3 },
    backups: { count: 1, last_good: { name: 'b.rwbackup', created: '2026-12-14T03:00:00Z', size: 1048576 }, last_run: null },
    plugins: { enabled: true, installed: 2, problems: [] },
    updates: { running: '0.9.6', newest: '0.9.6', newer: false, downloaded: null, download_failed: null, mode: 'off', problem: null },
    mqtt: { enabled: true, listening: '0.0.0.0:1883', clients: 1 },
    lan_agent: { configured: false },
    counts: { entities: 10, automations: 2, automations_on: 1 },
    recent_problems: [],
  }
}

describe('health checks', () => {
  it('finds nothing on a healthy server', () => {
    expect(concerns(healthy(), 0, NOW)).toEqual([])
  })
  it('points out what needs a look', () => {
    const h = healthy()
    h.plugins.problems = [{ id: 'runewatt.hue', name: 'Hue', status: 'crashed', needs_setup: false, last_error: 'boom' }]
    h.disk = { mount: '/', available: 100 * 1048576, total: 64 * 1024 ** 3 }
    h.backups.last_good = { name: 'old', created: '2026-11-01T00:00:00Z', size: 1 }
    h.lan_agent = { configured: true, address: '10.0.0.2:9299', reachable: false }
    h.clock_synced = false
    h.recent_problems = [{ seq: 1, at: NOW, level: 'error', target: 'x', message: 'bad' }]
    h.updates.newer = true
    h.not_answering = { count: 1, after_minutes: 10, devices: [{ device_id: 'd1', name: 'Porch', entities: 2, since: new Date(NOW).toISOString(), entity_id: 'camera.porch' }] }
    expect(concerns(h, 0, NOW)).toEqual(['plugins', 'devices', 'disk', 'backup', 'lan_agent', 'clock', 'errors', 'update'])
    expect(concerns(healthy(), 300, NOW)).toEqual(['clock'])
  })
  it('formats sizes and durations', () => {
    expect(bytes(0)).toBe('0 B')
    expect(bytes(5 * 1048576)).toBe('5.0 MiB')
    expect(duration(86_400 + 7200)).toBe('1 d 2 h')
    expect(duration(125 * 60)).toBe('2 h 5 min')
  })
})

describe('the health page', () => {
  it('shows problems with links and restarts after confirming', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:any(.*)*', component: { template: '<div />' } }] })
    app = createApp(HealthView).use(createPinia()).use(router)
    const report = healthy()
    // The browser's clock: no skew, and a fresh backup.
    report.now = new Date().toISOString()
    report.backups.last_good!.created = report.now
    report.plugins.problems = [{ id: 'runewatt.hue', name: 'Hue', status: 'crashed', needs_setup: true, last_error: null }]
    report.not_answering = { count: 3, after_minutes: 10, devices: [
      { device_id: 'dev1', name: 'Porch camera', entities: 4, since: new Date(Date.parse(report.now) - 2 * 3600_000 - 5 * 60_000).toISOString(), entity_id: 'camera.porch' },
      { device_id: null, name: 'Lone sensor', entities: 1, since: new Date(Date.parse(report.now) - 20 * 60_000).toISOString(), entity_id: 'sensor.lone' },
    ] }
    const send = vi.fn(async (msg: Record<string, unknown>) => (msg.type === 'runewatt/health' ? report : { restarting: true }))
    const hass = useHass()
    ;(hass as unknown as { conn: unknown }).conn = { sendMessagePromise: send }
    hass.status = 'connected'
    app.mount(el)
    await settle()
    expect(el.querySelector('[data-testid=health-summary]')!.textContent).toContain('2 things need a look')
    const links = [...el.querySelectorAll('[data-testid=plugin-problems] a')].map((a) => a.getAttribute('href'))
    expect(links).toEqual(['/plugins?plugin=runewatt.hue', '/plugins?logs=runewatt.hue'])
    const down = el.querySelector('[data-testid=not-answering]')!
    expect(down.textContent).toContain('Porch camera')
    expect(down.textContent).toContain('Unavailable for 2 h 5 min')
    expect(down.textContent).toContain('sensor.lone')
    expect(down.textContent).toContain('And 1 more.')
    expect([...down.querySelectorAll('a')].map((a) => a.getAttribute('href'))).toEqual(['/entities?device=dev1'])

    // Cancelled: nothing is sent.
    vi.stubGlobal('confirm', () => false)
    el.querySelector<HTMLButtonElement>('[data-testid=restart]')!.click()
    await settle()
    expect(send).not.toHaveBeenCalledWith(expect.objectContaining({ type: 'runewatt/restart' }))

    vi.stubGlobal('confirm', () => true)
    el.querySelector<HTMLButtonElement>('[data-testid=restart]')!.click()
    await settle()
    expect(send).toHaveBeenCalledWith({ type: 'runewatt/restart', confirm: true })
    expect(el.textContent).toContain('Restarting…')
    // The server goes away and comes back: the page reads it again.
    hass.status = 'reconnecting'
    await settle()
    hass.status = 'connected'
    await settle()
    expect(el.textContent).not.toContain('Restarting…')
    expect(send.mock.calls.filter(([m]) => m.type === 'runewatt/health')).toHaveLength(2)
  })
})
