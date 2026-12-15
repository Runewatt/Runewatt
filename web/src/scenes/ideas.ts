// Ideas for a first scene, made from what the house has: "Good night" turns the lights off and
// closes the shades, "Movie time" dims a room with a TV. Like automation ideas (see
// automations/ideas.ts), each opens in the editor unsaved.

import type { HassEntity } from '@/ha/types'
import { t } from '@/i18n'
import { domainOf, entityName } from '@/utils/entity'
import { cls, isShade, live, named, type IdeaInput } from '@/automations/ideas'
import type { SceneDoc, SceneTarget } from './types'

export interface SceneIdea {
  key: string
  icon: string
  title: string
  detail: string
  doc: SceneDoc
}

/** A light that dims: anything with a color mode beyond plain on and off. */
const dims = (e: HassEntity) => {
  const modes = e.attributes.supported_color_modes
  return Array.isArray(modes) && modes.some((m) => m !== 'onoff')
}
const isTv = (e: HassEntity) => domainOf(e.entity_id) === 'media_player' && (cls(e) === 'tv' || /\btv\b|television|projector/i.test(`${e.entity_id} ${entityName(e)}`))

function scene(name: string, icon: string, targets: [HassEntity, SceneTarget][]): SceneDoc {
  return { name, icon, entities: Object.fromEntries(targets.map(([e, to]) => [e.entity_id, to])) }
}

export function sceneIdeas(input: IdeaInput): SceneIdea[] {
  const all = [...[...input.groups.values()].flat(), ...input.ungrouped].filter(live)
  const lights = all.filter((e) => domainOf(e.entity_id) === 'light')
  const shades = all.filter(isShade)
  const out: SceneIdea[] = []

  if (lights.length + shades.length) {
    const title = t('si.good_night')
    const locks = all.filter((e) => domainOf(e.entity_id) === 'lock')
    const what = [...lights, ...shades, ...locks]
    out.push({ key: 'good-night', icon: 'moon', title, detail: named(what), doc: scene(title, 'mdi:weather-night', [...lights.map((e) => [e, 'off'] as [HassEntity, SceneTarget]), ...shades.map((e) => [e, 'closed'] as [HassEntity, SceneTarget]), ...locks.map((e) => [e, 'locked'] as [HassEntity, SceneTarget])]) })
  }

  // A room with a TV and lights or shades to set for it: the one with the most to set.
  const rooms = input.areas
    .map((a) => {
      const here = (input.groups.get(a.area_id) ?? []).filter(live)
      return { area: a, tv: here.some(isTv), set: here.filter((e) => domainOf(e.entity_id) === 'light' || isShade(e)) }
    })
    .filter((r) => r.tv && r.set.length)
    .sort((a, b) => b.set.length - a.set.length)
  const room = rooms[0]
  if (room) {
    const title = t('si.movie', { area: room.area.name })
    const to = (e: HassEntity): SceneTarget => (isShade(e) ? 'closed' : dims(e) ? { state: 'on', brightness: 40 } : 'off')
    out.push({ key: 'movie', icon: 'play', title, detail: named(room.set), doc: scene(title, 'mdi:movie-open', room.set.map((e) => [e, to(e)])) })
  }

  if (shades.length) {
    const title = t('si.morning')
    out.push({ key: 'morning', icon: 'sunrise', title, detail: named(shades), doc: scene(title, 'mdi:weather-sunny', shades.map((e) => [e, 'open'])) })
  }
  return out
}
