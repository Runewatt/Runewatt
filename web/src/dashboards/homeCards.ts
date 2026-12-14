// What the home-page cards show: the welcome header's name, the climate card's reading and
// comfort word, the mood card's tiles and the breadcrumb bar's mute button. Pure functions of
// the entities, so they're tested without a page (homeCards.test.ts).

import type { HassEntities, HassEntity } from '@/ha/types'
import { tOr } from '@/i18n'
import { cap, domainOf, entityName } from '@/utils/entity'
import type { Card } from './types'

/** The first word of a person's name, for "Welcome home, Sam." ('' when there's none). */
export function firstName(name: string | null | undefined): string {
  return (name ?? '').trim().split(/\s+/)[0] ?? ''
}

// ------------------------------------------------------------------ climate

export type Comfort = 'cool' | 'right' | 'warm'

/** The comfortable range in a unit: the card's own, else 68–76 °F or 20–24.5 °C. */
export function comfortRange(card: Card, unit: string): [number, number] {
  const f = unit === '°F'
  const lo = card.options?.comfort_low ?? (f ? 68 : 20)
  const hi = card.options?.comfort_high ?? (f ? 76 : 24.5)
  return lo < hi ? [lo, hi] : [f ? 68 : 20, f ? 76 : 24.5]
}

export function comfortOf(temp: number, [lo, hi]: [number, number]): Comfort {
  return temp < lo ? 'cool' : temp > hi ? 'warm' : 'right'
}

const num = (e: HassEntity | undefined): number | null => {
  if (!e || e.state.trim() === '') return null
  const n = Number(e.state)
  return Number.isFinite(n) ? n : null
}
const unitOf = (e: HassEntity) => String(e.attributes.unit_of_measurement ?? '')
export const isTemperature = (e: HassEntity) => e.attributes.device_class === 'temperature' || /^°[CF]$/.test(unitOf(e))
export const isHumidity = (e: HassEntity) => e.attributes.device_class === 'humidity' || (unitOf(e) === '%' && /humid/.test(e.entity_id))

export interface Reading {
  id: string
  name: string
  value: number
}
export interface IndoorClimate {
  /** The combined temperature, or null while no sensor has a number. */
  temperature: number | null
  humidity: number | null
  unit: string
  temps: Reading[]
  humidities: Reading[]
}

/** "Den Temperature" reads as "Den" in a list of temperatures. */
const placeName = (name: string) => name.replace(/\s+(temperature|humidity)$/i, '') || name

const mean = (xs: number[]) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : null)

/** A climate card's sensors read together: their average (or the first one's reading). */
export function indoorClimate(card: Card, entities: HassEntities, fallbackUnit: string): IndoorClimate {
  const temps: Reading[] = []
  const humidities: Reading[] = []
  let unit = ''
  for (const id of card.entities ?? []) {
    const e = entities[id]
    const v = num(e)
    if (!e || v === null) continue
    const r = { id, name: placeName(entityName(e)), value: v }
    if (isTemperature(e)) {
      // Readings in another unit than the first one's would skew the average: leave them out.
      const u = unitOf(e) || fallbackUnit
      if (!unit) unit = u
      if (u === unit) temps.push(r)
    } else if (isHumidity(e)) humidities.push(r)
  }
  const first = card.options?.combine === 'first'
  const pick = (rs: Reading[]) => (first ? (rs[0]?.value ?? null) : mean(rs.map((r) => r.value)))
  return { temperature: pick(temps), humidity: pick(humidities), unit: unit || fallbackUnit, temps, humidities }
}

// ------------------------------------------------------------------ mood

export interface MoodTile {
  /** The select's option, or the scene's or script's entity id. */
  key: string
  label: string
  icon: string
  active: boolean
  service: string
  entity: string
  data?: { option: string }
}

/** Icons for common mode and scene names; anything else gets a sparkle. */
const ICON_WORDS: [RegExp, string][] = [
  [/morning|wake|sunrise/, 'sunrise'],
  [/evening|sunset|dinner/, 'sunset'],
  [/night|sleep|bed|goodnight/, 'moon'],
  [/guest|party|visit/, 'people'],
  [/vacation|holiday|travel/, 'suitcase'],
  [/away|leave|out/, 'logout'],
  [/movie|cinema|tv|film/, 'monitor'],
  [/relax|calm|read/, 'leaf'],
  [/home/, 'home'],
]
export function moodIcon(name: string): string {
  const n = name.toLowerCase()
  return ICON_WORDS.find(([re]) => re.test(n))?.[1] ?? 'sparkle'
}

/** A select option as words: a known mode's name ("At home"), else the option, capitalized. */
export function optionLabel(option: string): string {
  return tOr(`mood.${option.toLowerCase()}`, cap(option.replace(/_/g, ' ')))
}

/** How long a scene counts as the one in use after it was turned on. */
export const SCENE_FRESH_MS = 6 * 3600_000

/** The tiles a mood card draws: a select's options (or the ones it shows), or its scenes and scripts. */
export function moodTiles(card: Card, entities: HassEntities, now = Date.now()): MoodTile[] {
  const labels = card.options?.labels ?? {}
  const icons = card.options?.icons ?? {}
  if (card.entity) {
    const e = entities[card.entity]
    const all = Array.isArray(e?.attributes.options) ? (e.attributes.options as unknown[]).filter((o): o is string => typeof o === 'string') : []
    const shown = card.options?.show ? card.options.show.filter((o) => all.includes(o)) : all
    const domain = domainOf(card.entity)
    return shown.slice(0, 12).map((o) => ({
      key: o,
      label: labels[o] ?? optionLabel(o),
      icon: icons[o] ?? moodIcon(o),
      active: e?.state === o,
      service: `${domain}.select_option`,
      entity: card.entity!,
      data: { option: o },
    }))
  }
  // Scenes keep the time they were last turned on as their state: the newest recent one is in use.
  const ids = (card.entities ?? []).filter((id) => entities[id])
  const when = (id: string) => (domainOf(id) === 'scene' ? Date.parse(entities[id]!.state) : NaN)
  const fresh = ids.filter((id) => now - when(id) < SCENE_FRESH_MS)
  const newest = fresh.sort((a, b) => when(b) - when(a))[0]
  return (card.entities ?? []).map((id) => {
    const e = entities[id]
    const name = e ? entityName(e) : id
    return {
      key: id,
      label: labels[id] ?? name,
      icon: icons[id] ?? (typeof e?.attributes.icon === 'string' ? e.attributes.icon : moodIcon(name)),
      active: domainOf(id) === 'script' ? e?.state === 'on' : id === newest,
      service: `${domainOf(id)}.turn_on`,
      entity: id,
    }
  })
}

// ------------------------------------------------------------------ mute

/** media_player supported_features bit for muting. */
const VOLUME_MUTE = 8

/** What's playing that can be muted, and whether all of it already is. */
export function muteTargets(entities: HassEntities): { ids: string[]; muted: boolean } {
  const ids: string[] = []
  let muted = true
  for (const e of Object.values(entities)) {
    if (domainOf(e.entity_id) !== 'media_player' || e.state !== 'playing') continue
    if (!(Number(e.attributes.supported_features ?? 0) & VOLUME_MUTE)) continue
    ids.push(e.entity_id)
    if (e.attributes.is_volume_muted !== true) muted = false
  }
  return { ids, muted: ids.length > 0 && muted }
}
