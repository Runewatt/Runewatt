<script setup lang="ts">
import { computed } from 'vue'
import SceneChip from '@/components/SceneChip.vue'
import ThemeSubtitle from './ThemeSubtitle.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useNow } from '@/composables/useNow'
import { cap, domainOf, entityName, formatNumber } from '@/utils/entity'
import { locale, t } from '@/i18n'
import { vBusy } from '@/composables/busy'
import type { HassEntity } from '@/ha/types'
import { openHouseOpenings } from './openings'
import { SUMMARY_PARTS, type HouseSummary, type SummaryPart } from './types'

// The dashboard's settings for it (`summary`): what it says, what it leaves out, which temperatures it reads.
const props = defineProps<{ options?: HouseSummary }>()

const hass = useHass()
const ui = useUi()
const now = useNow(60_000)

const says = computed(() => new Set<SummaryPart>(props.options?.parts ?? SUMMARY_PARTS))
const ignored = computed(() => new Set(props.options?.ignore ?? []))
const counted = computed(() => hass.entityList.filter((e) => !ignored.value.has(e.entity_id)))

const scenes = computed(() => (says.value.has('scenes') ? hass.entityList.filter((e) => domainOf(e.entity_id) === 'scene') : []))
const lightsOn = computed(() => (says.value.has('lights') ? counted.value.filter((e) => domainOf(e.entity_id) === 'light' && e.state === 'on') : []))

// ---------- The house in one sentence ----------
const greeting = computed(() => {
  const h = new Date(now.value).getHours()
  if (h < 5) return t('hh.still_up')
  if (h < 12) return t('hh.morning')
  if (h < 18) return t('hh.afternoon')
  return t('hh.evening')
})

interface Phrase {
  text: string
  target?: string // entity to open
  action?: 'lights'
  /** Punctuation that follows a tappable phrase, kept on its line (lines can break after a button). */
  tail?: string
}

function glued(parts: Phrase[]): Phrase[] {
  const out: Phrase[] = []
  for (const p of parts) {
    const prev = out[out.length - 1]
    const m = prev && (prev.target || prev.action) && !p.target && !p.action ? p.text.match(/^[.,;:!?。、，]+/) : null
    if (!m) {
      out.push({ ...p })
      continue
    }
    prev!.tail = m[0]
    const rest = p.text.slice(m[0].length)
    if (rest) out.push({ ...p, text: rest })
  }
  return out
}

/** A translated sentence with its `{slots}` filled by tappable phrases, in the order the language puts them. */
function fill(text: string, slots: Record<string, Phrase>): Phrase[] {
  const out: Phrase[] = []
  let last = 0
  for (const m of text.matchAll(/\{(\w+)\}/g)) {
    const slot = slots[m[1]!]
    if (!slot) continue
    if (m.index > last) out.push({ text: text.slice(last, m.index) })
    out.push(slot)
    last = m.index + m[0].length
  }
  if (last < text.length) out.push({ text: text.slice(last) })
  return out
}
// English lowercases names inside a sentence ("in the kitchen"); other languages keep them as written.
const mid = (s: string) => (locale.value === 'en' ? s.toLowerCase() : s)

const unit = computed(() => hass.config?.unit_system.temperature ?? '°')
const deg = (v: number) => `${formatNumber(v, '°')}${unit.value === '°F' ? '°' : '°'}`

interface Reading {
  id: string
  value: number
}
// A thermostat's or a weather entity's own temperature, else a sensor's state.
function reading(id: string | undefined): Reading | null {
  const e = id ? hass.entities[id] : undefined
  if (!e) return null
  const d = domainOf(e.entity_id)
  const v = d === 'climate' ? e.attributes.current_temperature : d === 'weather' ? e.attributes.temperature : e.state
  const n = typeof v === 'number' ? v : typeof v === 'string' && v.trim() ? Number(v) : NaN
  return Number.isFinite(n) ? { id: e.entity_id, value: n } : null
}
// The temperatures the dashboard names, else the first thermostat or room sensor inside, and the weather or an outdoor sensor outside.
function temperatures(ents: HassEntity[]) {
  const o = props.options
  const pick = (named: string | undefined, guesses: HassEntity[]) => (named ? reading(named) : (guesses.map((g) => reading(g.entity_id)).find(Boolean) ?? null))
  const inside = pick(o?.inside, [
    ...ents.filter((e) => domainOf(e.entity_id) === 'climate' && typeof e.attributes.current_temperature === 'number').slice(0, 1),
    ...ents.filter((e) => e.attributes.device_class === 'temperature' && domainOf(e.entity_id) === 'sensor' && hass.areaName(e.entity_id) && !/out/i.test(e.entity_id)).slice(0, 1),
  ])
  const outside = pick(o?.outside, [
    ...ents.filter((e) => domainOf(e.entity_id) === 'weather' && typeof e.attributes.temperature === 'number').slice(0, 1),
    ...ents.filter((e) => e.attributes.device_class === 'temperature' && /out/i.test(e.entity_id)).slice(0, 1),
  ])
  return { inside, outside }
}

const summary = computed<Phrase[][]>(() => {
  const ents = counted.value
  const out: Phrase[][] = []
  const say = says.value

  const lit = lightsOn.value
  if (!say.has('lights')) {
    // Left out of the summary.
  } else if (lit.length) {
    const rooms = new Set(lit.map((l) => hass.areaName(l.entity_id)).filter(Boolean))
    const lights: Phrase = { text: t('hh.lights', { count: lit.length }), action: 'lights' }
    const text = rooms.size > 1 ? t('hh.in_rooms', { n: rooms.size }) : rooms.size === 1 ? t('hh.in_room', { room: mid([...rooms][0]!) }) : t('hh.lights_alone')
    out.push(fill(text, { lights }))
  } else if (ents.some((e) => domainOf(e.entity_id) === 'light')) {
    out.push([{ text: t('hh.all_off') }])
  }

  const temps = say.has('temperature') ? temperatures(ents) : null
  if (temps?.inside) {
    const inP: Phrase = { text: t('hh.inside', { temp: deg(temps.inside.value) }), target: temps.inside.id }
    if (temps.outside) {
      out.push(fill(t('hh.temps'), { inside: inP, outside: { text: t('hh.outside', { temp: deg(temps.outside.value) }), target: temps.outside.id } }))
    } else out.push(fill(t('hh.temp'), { inside: inP }))
  }

  const openings = say.has('openings') ? openHouseOpenings(ents, hass.hiddenEntities, hass.entityDevice) : []
  const locks = say.has('locks') ? ents.filter((e) => domainOf(e.entity_id) === 'lock') : []
  const unlocked = locks.filter((e) => e.state === 'unlocked')
  if (openings.length) {
    const first = openings[0]!
    const area = hass.areaName(first.entity_id)
    const name = mid(entityName(first, area))
    const label = area ? t('hh.area_thing', { area: mid(area), name }) : t('hh.the', { name })
    if (openings.length === 1) out.push(fill(t('hh.is_open'), { thing: { text: cap(label), target: first.entity_id } }))
    else out.push(fill(t('hh.sentence'), { what: { text: t('hh.openings', { count: openings.length }), target: first.entity_id } }))
  }
  if (unlocked.length) {
    out.push(fill(t('hh.unlocked'), { thing: { text: cap(mid(entityName(unlocked[0]!))), target: unlocked[0]!.entity_id } }))
  } else if (locks.length === 1) {
    out.push(fill(t('hh.locked'), { thing: { text: cap(t('hh.the', { name: mid(entityName(locks[0]!)) })), target: locks[0]!.entity_id } }))
  } else if (locks.length) {
    out.push(fill(t('hh.sentence'), { what: { text: t('hh.all_locked'), target: locks[0]!.entity_id } }))
  }
  return out
})

const litColor = computed(() => {
  const cols = lightsOn.value.map((l) => l.attributes.rgb_color).filter((c): c is number[] => Array.isArray(c))
  if (!cols.length) return 'var(--glow)'
  const avg = [0, 1, 2].map((i) => Math.round(cols.reduce((s, c) => s + (c[i] ?? 0), 0) / cols.length))
  return `rgb(${avg.join(' ')})`
})

// Until the server answers for the lights, the phrase shows it and a second press does nothing.
const switching = computed(() => lightsOn.value.some((l) => hass.pending(l.entity_id)))
function allLightsOff() {
  const ids = lightsOn.value.map((l) => l.entity_id)
  if (ids.length && !switching.value) hass.callService('light', 'turn_off', undefined, { entity_id: ids }).catch(() => {})
}
</script>

<template>
  <header class="hero" :style="{ '--hero-lit': litColor, '--hero-lit-n': Math.min(1, lightsOn.length / 5) }">
      <p class="greet">{{ hass.config ? t('hh.greet', { greeting, home: hass.config.location_name }) : t('hh.greet_alone', { greeting }) }}</p>
      <h1 class="summary">
        <template v-for="(sentence, si) in summary" :key="si">
          <span class="sentence">
            <template v-for="(p, pi) in glued(sentence)" :key="pi">
              <span v-if="p.action === 'lights'" class="glue"
                ><button class="phrase lights" type="button" v-busy="switching" @click="allLightsOff" :aria-label="t('hh.turn_all_off', { what: p.text })">
                  {{ p.text }}<span class="hint" aria-hidden="true">{{ t('hh.turn_off') }}</span></button
                >{{ p.tail }}</span
              >
              <span v-else-if="p.target" class="glue"
                ><button class="phrase" type="button" @click="ui.openEntity(p.target)">{{ p.text }}</button>{{ p.tail }}</span
              >
              <template v-else>{{ p.text }}</template>
            </template>
          </span>
          {{ ' ' }}
        </template>
        <span v-if="!summary.length" class="sentence">{{ t('hh.quiet') }}</span>
      </h1>
      <ThemeSubtitle />
      <div v-if="scenes.length" class="scenes" role="group" :aria-label="t('nav.scenes')">
        <SceneChip v-for="s in scenes" :key="s.entity_id" :entity="s" />
      </div>
    </header>
</template>

<style scoped>
.hero {
  margin: 8px 0 36px;
  max-width: 980px;
}
.greet {
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  font-family: var(--label-font, var(--font-body));
  text-transform: var(--label-transform, none);
  font-variant-caps: var(--label-caps, normal);
  letter-spacing: var(--label-tracking, normal);
  margin-bottom: 10px;
}
.glue {
  white-space: nowrap;
}
.glue > .phrase {
  white-space: normal;
}
.summary {
  font-size: clamp(2rem, 4.6vw, 3.6rem);
  font-weight: 560;
  font-stretch: 88%;
  line-height: 1.08;
  letter-spacing: -0.025em;
  text-wrap: pretty;
}
.sentence {
  display: inline;
}
.phrase {
  font: inherit;
  letter-spacing: inherit;
  color: inherit;
  text-align: inherit;
  text-decoration: underline;
  text-decoration-thickness: 0.045em;
  text-underline-offset: 0.14em;
  text-decoration-color: color-mix(in oklab, var(--ink) 26%, transparent);
  border-radius: 0.15em;
  transition: text-decoration-color 200ms, background-color 200ms;
}
.phrase:hover {
  text-decoration-color: var(--accent);
}
.phrase.lights {
  position: relative;
  text-decoration-thickness: 0.07em;
  text-decoration-color: var(--hero-lit);
  text-shadow: 0 0 calc(0.5em * var(--hero-lit-n) * var(--glow-k)) color-mix(in oklab, var(--hero-lit) 70%, transparent);
}
.hint {
  position: absolute;
  left: 0;
  top: 100%;
  margin-top: 0.4em;
  font-family: var(--font-body);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  letter-spacing: 0;
  text-shadow: none;
  padding: 3px 10px;
  border-radius: var(--radius-pill);
  background: var(--ink);
  color: var(--bg);
  opacity: 0;
  transform: translateY(-4px);
  transition: opacity 160ms, transform 160ms var(--ease-out);
  pointer-events: none;
  white-space: nowrap;
}
.phrase.lights:hover .hint,
.phrase.lights:focus-visible .hint {
  opacity: 1;
  transform: none;
}
.scenes {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  margin-top: 30px;
}
</style>
