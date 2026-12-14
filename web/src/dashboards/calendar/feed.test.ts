import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { ClientCommand } from '@/ha/types'
import { MAX_CALENDARS, MAX_RANGE_MS, clearCalendarCache, readCalendars } from './feed'

const start = Date.parse('2026-12-14T05:00:00Z')
const end = Date.parse('2026-12-21T05:00:00Z')

type Send = Parameters<typeof readCalendars>[0]
function sender() {
  const sent: ClientCommand[] = []
  const calls = vi.fn((msg: ClientCommand) => {
    sent.push(msg)
    return Promise.resolve({ 'calendar.family': { events: [] } })
  })
  return { send: calls as unknown as Send, calls, sent }
}

describe('reading calendars', () => {
  beforeEach(() => clearCalendarCache())

  it('asks once for the same calendars and range, even at the same time', async () => {
    const { send, calls, sent } = sender()
    await Promise.all([readCalendars(send, ['calendar.b', 'calendar.a'], start, end, 60_000), readCalendars(send, ['calendar.a', 'calendar.b', 'calendar.a'], start, end, 60_000)])
    expect(calls).toHaveBeenCalledTimes(1)
    expect(sent[0]).toEqual({ type: 'runewatt/calendars/events', entity_ids: ['calendar.a', 'calendar.b'], start: '2026-12-14T05:00:00.000Z', end: '2026-12-21T05:00:00.000Z' })
    // Cached while young enough, asked again once older.
    await readCalendars(send, ['calendar.a', 'calendar.b'], start, end, 60_000)
    expect(calls).toHaveBeenCalledTimes(1)
    await readCalendars(send, ['calendar.a', 'calendar.b'], start, end, 60_000, Date.now() + 61_000)
    expect(calls).toHaveBeenCalledTimes(2)
    // Another range is another request.
    await readCalendars(send, ['calendar.a', 'calendar.b'], start, end + 1, 60_000)
    expect(calls).toHaveBeenCalledTimes(3)
  })

  it('stays inside the API bounds', async () => {
    const { send, sent } = sender()
    const many = Array.from({ length: 30 }, (_, i) => `calendar.c${String(i).padStart(2, '0')}`)
    await readCalendars(send, many, start, start + 2 * MAX_RANGE_MS, 0)
    const msg = sent[0] as unknown as { entity_ids: string[]; start: string; end: string }
    expect(msg.entity_ids).toHaveLength(MAX_CALENDARS)
    expect(Date.parse(msg.end) - Date.parse(msg.start)).toBe(MAX_RANGE_MS)
  })

  it('does not cache a failed read', async () => {
    const calls = vi.fn(() => Promise.reject(new Error('offline')))
    const send = calls as unknown as Send
    await expect(readCalendars(send, ['calendar.a'], start, end, 60_000)).rejects.toThrow('offline')
    await expect(readCalendars(send, ['calendar.a'], start, end, 60_000)).rejects.toThrow('offline')
    expect(calls).toHaveBeenCalledTimes(2)
  })
})
