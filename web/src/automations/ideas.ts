// Ideas for a first automation, made from what the house has: a leak sensor gets "tell me when
// it finds water", shades get "close them at sunset", a room with motion and lights gets
// "lights on when someone comes in". Each is a whole automation the editor opens unsaved, so
// the owner sees exactly what it does and changes it before anything runs.

import type { HassEntity } from '@/ha/types'
import { locale, t } from '@/i18n'
import { domainOf, entityName } from '@/utils/entity'
import type { AutomationDoc, Block } from './types'

export interface Idea {
  key: string
  icon: string
  title: string
  /** The things it works on, by name. */
  detail: string
  doc: AutomationDoc
}

export interface IdeaInput {
  areas: { area_id: string; name: string }[]
  /** Each room's entities, as Home lays them out (hidden and diagnostic ones are already gone). */
  groups: Map<string, HassEntity[]>
  ungrouped: HassEntity[]
}

/** At most this many ideas show at once: a few good ones beat a catalog. */
export const MAX_IDEAS = 4
/** Shades this kind of cover isn't: they open for cars and people, never on a timer. */
const NOT_SHADES = new Set(['garage', 'gate', 'door', 'damper', 'window'])
/** The template that names the sensor that fired, in a notification. */
const FIRED = '{{ trigger.to_state.name }}'

export const cls = (e: HassEntity) => (typeof e.attributes.device_class === 'string' ? e.attributes.device_class : '')
export const live = (e: HassEntity) => e.state !== 'unavailable'
const ids = (xs: HassEntity[]) => xs.map((e) => e.entity_id)
/** A cover that shades a window, not one people or cars go through. */
export const isShade = (e: HassEntity) => domainOf(e.entity_id) === 'cover' && !NOT_SHADES.has(cls(e))

/** "Kitchen 1, Kitchen 2 and Playroom 1", or the first three and how many more. */
export function named(xs: HassEntity[]): string {
  const names = xs.map((e) => entityName(e))
  if (names.length > 3) return t('as.and_more', { list: names.slice(0, 3).join(', '), count: names.length - 3 })
  return names.length > 1 ? new Intl.ListFormat(locale.value, { type: 'conjunction' }).format(names) : (names[0] ?? '')
}

const note = (title: string, message: string): Block => ({ action: 'persistent_notification.create', data: { title, message } })
const doc = (alias: string, triggers: Block[], actions: Block[], mode = 'single'): AutomationDoc => ({ alias, description: '', mode, triggers, conditions: [], actions })

export function automationIdeas(input: IdeaInput): Idea[] {
  const all = [...[...input.groups.values()].flat(), ...input.ungrouped].filter(live)
  const of = (domain: string, keep: (e: HassEntity) => boolean = () => true) => all.filter((e) => domainOf(e.entity_id) === domain && keep(e))
  const sensors = (...classes: string[]) => of('binary_sensor', (e) => classes.includes(cls(e)))
  const out: Idea[] = []

  const leaks = sensors('moisture')
  if (leaks.length) {
    const title = t('ai.leak')
    out.push({ key: 'leak', icon: 'droplet', title, detail: named(leaks), doc: doc(title, [{ trigger: 'state', entity_id: ids(leaks), to: 'on' }], [note(title, t('ai.leak_msg', { name: FIRED }))], 'queued') })
  }

  // A camera or doorbell that tells people from motion: the one at the door first.
  const people = of('binary_sensor', (e) => /_person$/.test(e.entity_id))
  const door = people.find((e) => /doorbell/i.test(`${e.entity_id} ${entityName(e)}`)) ?? people.find((e) => /front|door|entry|porch/i.test(e.entity_id))
  if (door) {
    const title = t('ai.doorbell')
    out.push({ key: 'doorbell', icon: 'bell', title, detail: entityName(door), doc: doc(title, [{ trigger: 'state', entity_id: door.entity_id, to: 'on' }], [note(title, t('ai.doorbell_msg')), { delay: '00:02:00' }]) })
  }

  const doors = sensors('door', 'garage_door')
  if (doors.length) {
    const title = t('ai.door')
    out.push({ key: 'door', icon: 'door', title, detail: named(doors), doc: doc(title, [{ trigger: 'state', entity_id: ids(doors), to: 'on', for: '00:10:00' }], [note(title, t('ai.door_msg', { name: FIRED }))], 'queued') })
  }

  // A room with something that senses people and lights to turn on: the one with the most lights.
  const rooms = input.areas
    .map((a) => {
      const here = (input.groups.get(a.area_id) ?? []).filter(live)
      const motion = here.filter((e) => domainOf(e.entity_id) === 'binary_sensor' && ['motion', 'occupancy', 'presence'].includes(cls(e)) && !/_(animal|vehicle|package)$/.test(e.entity_id))
      return { area: a, motion, lights: here.filter((e) => domainOf(e.entity_id) === 'light') }
    })
    .filter((r) => r.motion.length && r.lights.length)
    .sort((a, b) => b.lights.length - a.lights.length)
  const room = rooms[0]
  if (room) {
    const title = t('ai.motion', { area: room.area.name })
    const sensor = room.motion[0]!.entity_id
    const target = { entity_id: ids(room.lights) }
    out.push({
      key: 'motion', icon: 'motion', title, detail: named(room.lights),
      doc: doc(title, [
        { trigger: 'state', entity_id: sensor, to: 'on', id: 'in' },
        { trigger: 'state', entity_id: sensor, to: 'off', for: '00:10:00', id: 'out' },
      ], [{ choose: [{ conditions: [{ condition: 'trigger', id: 'in' }], sequence: [{ action: 'light.turn_on', target }] }], default: [{ action: 'light.turn_off', target }] }], 'restart'),
    })
  }

  const shades = all.filter(isShade)
  if (shades.length) {
    const title = t('ai.shades_sunset')
    out.push({ key: 'shades-sunset', icon: 'sunset', title, detail: named(shades), doc: doc(title, [{ trigger: 'sun', event: 'sunset', offset: '0' }], [{ action: 'cover.close_cover', target: { entity_id: ids(shades) } }]) })
  }

  const lights = of('light')
  if (lights.length) {
    const title = t('ai.lights_dusk')
    out.push({ key: 'lights-dusk', icon: 'moon', title, detail: named(lights), doc: doc(title, [{ trigger: 'sun', event: 'sunset', offset: '-00:15:00' }], [{ action: 'light.turn_on', target: { entity_id: ids(lights) } }]) })
  }

  if (shades.length) {
    const title = t('ai.shades_morning')
    out.push({ key: 'shades-morning', icon: 'sunrise', title, detail: named(shades), doc: doc(title, [{ trigger: 'time', at: '08:00:00' }], [{ action: 'cover.open_cover', target: { entity_id: ids(shades) } }]) })
  }

  return out
}
