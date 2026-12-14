// Places and street map tiles for the location picker, looked up on OpenStreetMap by the
// Runewatt server (crates/runewatt-server/src/geo). The browser only ever talks to Runewatt.

import { HassCommandError } from '@/ha/client'
import type { ClientCommand } from '@/ha/types'
import { t, type Key } from '@/i18n'

/** One place found: what to call it, its full address, where it is and what it is. */
export interface Place {
  name: string
  detail: string
  lat: number
  lon: number
  kind: string
}

interface Conn {
  sendMessagePromise<T>(cmd: ClientCommand): Promise<T>
}

/** The shortest search sent to the server, and the pause in typing before it is. */
export const MIN_ONLINE_QUERY = 3
export const SEARCH_PAUSE_MS = 700

const KNOWN: readonly Key[] = ['lp.online_off', 'lp.online_busy', 'lp.online_unreachable']

/** Why an online lookup failed, in the app's language. */
export function lookupError(e: unknown): string {
  const key = e instanceof HassCommandError ? KNOWN.find((k) => k === e.translationKey) : undefined
  return t(key ?? 'lp.online_unreachable')
}

export function searchPlaces(conn: Conn, query: string, language: string, limit = 6): Promise<Place[]> {
  return conn.sendMessagePromise<Place[]>({ type: 'runewatt/geo/search', query, limit, language })
}

export function placeAt(conn: Conn, lat: number, lon: number, language: string): Promise<Place | null> {
  return conn.sendMessagePromise<Place | null>({ type: 'runewatt/geo/reverse', lat, lon, language })
}

/** A tile's address on this server. */
export function tilePath(z: number, x: number, y: number): string {
  return `/api/map/tiles/${z}/${x}/${y}.png`
}

/** A tile as a `blob:` address (the page's CSP allows pictures only from Runewatt, data: and blob:). */
export async function fetchTile(session: { baseUrl: string; token: string }, z: number, x: number, y: number, signal?: AbortSignal): Promise<string> {
  const res = await fetch(`${session.baseUrl}${tilePath(z, x, y)}`, { headers: { Authorization: `Bearer ${session.token}` }, signal })
  if (!res.ok) throw new Error(`tile ${z}/${x}/${y}: ${res.status}`)
  return URL.createObjectURL(await res.blob())
}
