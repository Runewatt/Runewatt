import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import { createRouter, createMemoryHistory } from 'vue-router'
import LogsView from './LogsView.vue'
import { useHass } from '@/stores/hass'
import { filterLogs, logLine, mergeLogs, MAX_RECORDS, type LogRecord } from '@/utils/serverLog'

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})
const settle = async () => {
  for (let i = 0; i < 6; i++) await nextTick()
}
const rec = (seq: number, level: LogRecord['level'], message: string): LogRecord => ({ seq, at: 1765700000000 + seq * 1000, level, target: 'runewatt_server', message })

describe('server log helpers', () => {
  it('filters by level and text', () => {
    const all = [rec(1, 'info', 'started'), rec(2, 'warning', 'slow bridge'), rec(3, 'error', 'Bridge failed')]
    expect(filterLogs(all, 'all', '')).toHaveLength(3)
    expect(filterLogs(all, 'warning', '').map((r) => r.seq)).toEqual([2, 3])
    expect(filterLogs(all, 'error', '').map((r) => r.seq)).toEqual([3])
    expect(filterLogs(all, 'all', ' BRIDGE ').map((r) => r.seq)).toEqual([2, 3])
  })
  it('merges in order without repeats and keeps the newest', () => {
    const merged = mergeLogs([rec(1, 'info', 'a'), rec(2, 'info', 'b')], [rec(2, 'info', 'b'), rec(3, 'info', 'c')])
    expect(merged.map((r) => r.seq)).toEqual([1, 2, 3])
    const many = Array.from({ length: MAX_RECORDS + 5 }, (_, i) => rec(i + 1, 'info', 'x'))
    const capped = mergeLogs([], many)
    expect(capped).toHaveLength(MAX_RECORDS)
    expect(capped[0]?.seq).toBe(6)
  })
  it('writes a line of text', () => {
    expect(logLine(rec(1, 'warning', 'slow'))).toMatch(/^\d{4}-\d\d-\d\dT.* WARNING runewatt_server: slow$/)
  })
})

describe('the logs page', () => {
  it('reads the log, follows it live, and filters it', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/', component: { template: '<div />' } }, { path: '/plugins', component: { template: '<div />' } }] })
    app = createApp(LogsView).use(createPinia()).use(router)
    let push: ((ev: { records: LogRecord[] }) => void) | undefined
    const send = vi.fn(async () => ({ records: [rec(1, 'info', 'listening'), rec(2, 'error', 'backup failed')] }))
    const subscribe = vi.fn(async (cb: (ev: { records: LogRecord[] }) => void) => { push = cb; return async () => {} })
    ;(useHass() as unknown as { conn: unknown }).conn = { sendMessagePromise: send, subscribeMessage: subscribe }
    app.mount(el)
    await settle()
    expect(subscribe).toHaveBeenCalledWith(expect.any(Function), { type: 'runewatt/logs/subscribe' })
    expect(send).toHaveBeenCalledWith(expect.objectContaining({ type: 'runewatt/logs' }))
    const rows = () => [...el.querySelectorAll('[data-testid=log-rows] li')].map((li) => li.textContent ?? '')
    expect(rows()).toHaveLength(2)
    push!({ records: [rec(2, 'error', 'backup failed'), rec(3, 'warning', 'slow plugin')] })
    await settle()
    expect(rows()).toHaveLength(3)
    expect(rows()[2]).toContain('slow plugin')

    const select = el.querySelector('select')!
    select.value = 'error'
    select.dispatchEvent(new Event('change'))
    await settle()
    expect(rows()).toHaveLength(1)
    expect(rows()[0]).toContain('backup failed')
    expect(el.querySelector('a[href="/plugins"]')).not.toBeNull()
  })
})
