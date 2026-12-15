// The Home dashboard Runewatt makes until the owner saves their own. Rather than a tile for
// every entity, it lays out what the house has: what's happening now (with the weather), the
// cameras, the thermostats, a section for each room with things to control,
// then the rest by kind (speakers and TVs, lights, shades, switches). Sensors and settings stay
// in the entity view: on Home they'd bury the controls.

import type { HassEntity } from '@/ha/types'
import { t, type Key } from '@/i18n'
import { domainOf, entityName } from '@/utils/entity'
import type { Card, Dashboard, Section } from './types'
import { MAX_CARD_ENTITIES, MAX_CARDS_PER_SECTION, MAX_SECTIONS, defaultSize, slugify } from './model'

export interface AreaInput {
  areas: { area_id: string; name: string }[]
  groups: Map<string, HassEntity[]>
  ungrouped: HassEntity[]
}

/** Things a person controls; a room with two or more of them gets its own section. */
const CONTROLS = ['media_player', 'light', 'cover', 'lock', 'fan', 'switch', 'input_boolean', 'valve', 'remote', 'vacuum', 'lawn_mower', 'water_heater', 'humidifier', 'siren', 'alarm_control_panel']
const rank = (id: string) => CONTROLS.indexOf(domainOf(id))

/** The kind sections that take what no room section shows, in page order. */
const KINDS: { id: string; title: Key; domains: string[] }[] = [
  { id: 'locks', title: 'gh.lock', domains: ['lock', 'alarm_control_panel'] },
  { id: 'speakers', title: 'gh.speakers', domains: ['media_player'] },
  { id: 'lights', title: 'hp.g_light', domains: ['light'] },
  { id: 'shades', title: 'gh.shades', domains: ['cover'] },
  { id: 'switches', title: 'gh.switches', domains: ['switch', 'fan', 'input_boolean', 'valve', 'remote'] },
  { id: 'more', title: 'gh.more', domains: ['vacuum', 'lawn_mower', 'water_heater', 'humidifier', 'siren'] },
]

/** Speakers first, then TVs and receivers, then the rest (consoles, computers): by what each is,
 *  never by what it's doing, so a card doesn't move when it starts playing. */
function playerRank(e: HassEntity): number {
  if (domainOf(e.entity_id) !== 'media_player') return 0
  const dc = cls(e), text = `${e.entity_id} ${entityName(e)}`
  if (dc === 'speaker' || /speaker|sonos|soundbar|\bamp\b/i.test(text)) return 0
  if (dc === 'tv' || dc === 'receiver' || /\btv\b|television|roku|projector|receiver|chromecast|apple.?tv|shield/i.test(text)) return 1
  return 2
}

/** On-or-off sensors worth a line in "Happening now", most urgent first. */
const HAPPENING: string[][] = [
  ['smoke', 'gas', 'carbon_monoxide', 'moisture', 'safety', 'tamper', 'problem'],
  ['door', 'garage_door', 'window', 'opening', 'lock'],
  ['occupancy', 'presence'],
  ['motion', 'moving', 'sound', 'vibration'],
]
/** Readings shown when a house has few controls: the ones people look at. */
const READINGS = ['temperature', 'humidity', 'carbon_dioxide', 'pm25', 'aqi', 'volatile_organic_compounds', 'illuminance']

const cls = (e: HassEntity) => String(e.attributes.device_class ?? '')
/** A placeholder kept for an entity no plugin has brought back yet. */
const placeholder = (e: HassEntity) => e.state === 'unavailable' && e.attributes.restored === true
/**
 * A control that can't be used from Home: gone, or one that has never said what it's doing (a
 * radio stick's own switch). A shade may not know where it is and still be moved.
 */
const dead = (e: HassEntity) => e.state === 'unavailable' || (e.state === 'unknown' && domainOf(e.entity_id) !== 'cover')
/** Camera detections ("Driveway person") come in a set per camera: they rank below motion. */
const detection = (e: HassEntity) => /\b(person|vehicle|animal|package|face|licen[cs]e plate)\b/i.test(entityName(e))

function happeningRank(e: HassEntity): number {
  if (domainOf(e.entity_id) !== 'binary_sensor') return -1
  const i = HAPPENING.findIndex((group) => group.includes(cls(e)))
  if (i >= 0) return i * 2 + (detection(e) ? 1 : 0)
  return detection(e) ? HAPPENING.length * 2 : -1
}

export function generateHome(input: AreaInput): Dashboard {
  const areaOf = new Map<string, string>()
  const inArea = new Map<string, HassEntity[]>(input.areas.map((a) => [a.area_id, [...(input.groups.get(a.area_id) ?? [])]]))
  // Something with no area that is named for one ("Pool Pump", with a Pool area) goes with it;
  // the longest name wins, so "Living Room Lamp" isn't in a "Living" area.
  const longest = [...input.areas].sort((a, b) => b.name.length - a.name.length)
  for (const e of input.ungrouped) {
    const name = entityName(e).toLowerCase()
    const a = longest.find((a) => a.name.trim() && name.startsWith(a.name.trim().toLowerCase() + ' '))
    if (a) inArea.get(a.area_id)!.push(e)
  }
  const all: HassEntity[] = []
  for (const a of input.areas)
    for (const e of inArea.get(a.area_id)!) {
      areaOf.set(e.entity_id, a.name)
      all.push(e)
    }
  all.push(...input.ungrouped.filter((e) => !areaOf.has(e.entity_id)))
  const live = all.filter((e) => !placeholder(e) && !(rank(e.entity_id) >= 0 && dead(e)))
  const of = (...domains: string[]) => live.filter((e) => domains.includes(domainOf(e.entity_id)))
  const byName = (a: HassEntity, b: HassEntity) => entityName(a).localeCompare(entityName(b)) || a.entity_id.localeCompare(b.entity_id)

  const sections: Section[] = []
  const cardIds = new Set<string>()
  const cardId = (base: string) => {
    let id = `c-${base.replace(/[^a-z0-9_]/g, '-')}`.slice(0, 40)
    while (cardIds.has(id)) id = `${id.slice(0, 36)}-${cardIds.size}`
    cardIds.add(id)
    return id
  }
  const entityCard = (e: HassEntity, title?: string): Card => {
    const type = domainOf(e.entity_id) === 'camera' ? ('image' as const) : ('tile' as const)
    return { id: cardId(e.entity_id), type, entity: e.entity_id, ...defaultSize(type, e.entity_id), ...(title ? { title } : {}) }
  }
  // `idBase` keeps a section's id the same whatever language its title is in.
  const addSection = (title: string, idBase: string, cards: Card[], columns = 6) => {
    if (!cards.length || sections.length >= MAX_SECTIONS) return
    sections.push({ id: slugify(idBase), title, columns, cards: cards.slice(0, MAX_CARDS_PER_SECTION) })
  }
  /**
   * Cards for things outside their room's section. A name other entities here share
   * ("Speakers" in five rooms) or a bare one ("2") gets its room in front.
   */
  const placed = (list: HassEntity[]): Card[] => {
    const names = new Map<string, number>()
    for (const e of list) names.set(entityName(e).toLowerCase(), (names.get(entityName(e).toLowerCase()) ?? 0) + 1)
    return list.map((e) => {
      const name = entityName(e)
      const area = areaOf.get(e.entity_id)
      const vague = (names.get(name.toLowerCase()) ?? 0) > 1 || name.length <= 3
      return entityCard(e, area && vague && !name.toLowerCase().includes(area.toLowerCase()) ? `${area} ${name}` : undefined)
    })
  }

  // Right now: what's going on and the weather. The scenes are in the greeting above.
  const now: Card[] = []
  const watched = live
    .map((e) => ({ e, r: happeningRank(e) }))
    .filter((x) => x.r >= 0)
    .sort((a, b) => a.r - b.r || byName(a.e, b.e))
    .slice(0, MAX_CARD_ENTITIES)
    .map((x) => x.e.entity_id)
  const weather = of('weather')[0]
  if (watched.length) now.push({ id: cardId('happening'), type: 'list', title: t('gh.happening'), entities: watched, options: { filter: 'active', empty: t('gh.all_quiet'), recent: 4 }, w: weather ? 4 : 6, h: 2 })
  if (weather) now.push({ id: cardId(weather.entity_id), type: 'weather', entity: weather.entity_id, w: watched.length ? 2 : 3, h: 2 })
  addSection(t('gh.right_now'), 'right now', now)

  // Cameras: a doorbell first, ones that are off last; the rest are on the Security dashboard.
  const doorbell = (e: HassEntity) => /doorbell/i.test(e.entity_id + entityName(e)) && !/package/i.test(e.entity_id + entityName(e))
  const cameras = of('camera').sort((a, b) => +(a.state === 'unavailable') - +(b.state === 'unavailable') || +doorbell(b) - +doorbell(a) || byName(a, b))
  // Three across, a column each: on a phone that's two across rather than six screens of cameras.
  addSection(t('gh.camera'), 'cameras', cameras.slice(0, 6).map((e) => ({ ...entityCard(e), w: 1 })), 3)

  addSection(t('gh.climate'), 'climate', placed(of('climate').sort(byName).slice(0, 12)))

  // Rooms with two or more things to control get a section; a lone one joins its kind below.
  const shown = new Set<string>()
  for (const a of input.areas) {
    const controls = inArea.get(a.area_id)!.filter((e) => !placeholder(e) && rank(e.entity_id) >= 0 && !dead(e))
    if (controls.length < 2) continue
    controls.sort((x, y) => rank(x.entity_id) - rank(y.entity_id) || byName(x, y))
    for (const e of controls) shown.add(e.entity_id)
    addSection(a.name, `room ${a.area_id}`, controls.map((e) => entityCard(e)))
  }
  for (const kind of KINDS) {
    const rest = of(...kind.domains).filter((e) => !shown.has(e.entity_id))
    rest.sort((a, b) => playerRank(a) - playerRank(b) || (areaOf.get(a.entity_id) ?? '￿').localeCompare(areaOf.get(b.entity_id) ?? '￿') || byName(a, b))
    addSection(t(kind.title), kind.id, placed(rest))
  }

  // A house with little to control (a weather station, air monitors) shows its readings.
  if (of(...CONTROLS, 'climate').length < 4) {
    const readings = of('sensor').filter((e) => READINGS.includes(cls(e))).sort(byName).slice(0, 12)
    addSection(t('hp.g_sensor'), 'readings', placed(readings))
  }
  return { format: 1, id: 'home', title: t('nav.home'), icon: 'home', sections, generated: true }
}
