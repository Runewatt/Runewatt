// Calendar events for a card, read with `runewatt/calendars/events` (docs/calendars.md): one
// request for all of a card's calendars and one bounded range. Answers are cached for a while
// and shared between cards, so switching views back and forth, or two cards on one wall, don't
// ask again. A card refetches when its range changes, every `everyMs`, and soon after one of
// its calendars changes state (an event starting or ending, or the provider refreshing).
import { computed, onBeforeUnmount, ref, watch, type Ref } from 'vue'
import { useHass } from '@/stores/hass'
import type { ClientCommand } from '@/ha/types'
import { fromAnswers, type CalEvent, type CalendarAnswers } from './events'
import { DAY, knownZone } from './time'

/** The API's own limits: calendars per request and the longest range. */
export const MAX_CALENDARS = 24
export const MAX_RANGE_MS = 366 * DAY
const MAX_CACHED = 24

interface Entry {
  at: number
  answers: CalendarAnswers
}
const cache = new Map<string, Entry>()
const pending = new Map<string, Promise<CalendarAnswers>>()

/** Forget cached answers (tests, and after signing out). */
export function clearCalendarCache() {
  cache.clear()
  pending.clear()
}

type Send = <T>(msg: ClientCommand) => Promise<T>

/**
 * The answers for `ids` over `[start, end)`, from the cache when younger than `maxAge` ms.
 * Requests for the same thing at the same time are made once.
 */
export async function readCalendars(send: Send, ids: string[], start: number, end: number, maxAge: number, now = Date.now()): Promise<CalendarAnswers> {
  const list = [...new Set(ids)].sort().slice(0, MAX_CALENDARS)
  const stop = Math.min(end, start + MAX_RANGE_MS)
  const key = `${list.join(',')}|${start}|${stop}`
  const hit = cache.get(key)
  if (hit && now - hit.at < maxAge) return hit.answers
  let p = pending.get(key)
  if (!p) {
    p = send<CalendarAnswers>({ type: 'runewatt/calendars/events', entity_ids: list, start: new Date(start).toISOString(), end: new Date(stop).toISOString() })
    pending.set(key, p)
  }
  try {
    const answers = await p
    cache.delete(key)
    cache.set(key, { at: Date.now(), answers })
    while (cache.size > MAX_CACHED) cache.delete(cache.keys().next().value!)
    return answers
  } finally {
    pending.delete(key)
  }
}

export interface Feed {
  events: Ref<CalEvent[]>
  /** Calendars whose provider couldn't answer. */
  unavailable: Ref<string[]>
  /** Nothing read yet / read / the last read failed. */
  status: Ref<'loading' | 'ready' | 'failed'>
  zone: Ref<string>
}

/**
 * A card's events. `range` is null while there's nothing to read. `everyMs` is how often to
 * read again; `maxAgeMs` how old a cached answer may be when the view changes.
 */
export function useCalendarFeed(ids: () => string[], range: () => { start: number; end: number } | null, everyMs: number, maxAgeMs = 5 * 60_000): Feed {
  const hass = useHass()
  const zone = computed(() => knownZone(hass.config?.time_zone))
  const answers = ref<CalendarAnswers>({})
  const status = ref<'loading' | 'ready' | 'failed'>('loading')
  let asked = 0

  async function load(force = false) {
    const conn = hass.conn
    const r = range()
    const list = ids()
    if (!conn || !r || !list.length) return
    const mine = ++asked
    try {
      const got = await readCalendars((msg) => conn.sendMessagePromise(msg), list, r.start, r.end, force ? 0 : maxAgeMs)
      if (mine !== asked) return
      answers.value = got
      status.value = 'ready'
    } catch {
      if (mine === asked) status.value = 'failed'
    }
  }

  const rangeKey = computed(() => {
    const r = range()
    return r ? `${ids().join(',')}|${r.start}|${r.end}` : ''
  })
  watch([rangeKey, () => hass.conn], () => void load(), { immediate: true })

  const timer = setInterval(() => void load(true), everyMs)
  // A calendar's state changes when an event starts or ends; read again shortly after, once
  // for a burst of changes.
  let soon: ReturnType<typeof setTimeout> | undefined
  watch(
    () => ids().map((id) => hass.entities[id]?.last_updated ?? '').join(),
    (_, before) => {
      if (!before) return
      clearTimeout(soon)
      soon = setTimeout(() => void load(true), 3000)
    },
  )
  onBeforeUnmount(() => {
    clearInterval(timer)
    clearTimeout(soon)
  })

  const parsed = computed(() => fromAnswers(answers.value, zone.value))
  return {
    events: computed(() => parsed.value.events) as Ref<CalEvent[]>,
    unavailable: computed(() => parsed.value.unavailable) as Ref<string[]>,
    status,
    zone,
  }
}
