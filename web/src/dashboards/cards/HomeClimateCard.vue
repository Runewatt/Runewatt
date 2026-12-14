<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { comfortOf, comfortRange, indoorClimate } from '../homeCards'
import { formatNumber, stateWord } from '@/utils/entity'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

// A thermostat (target and modes), or how warm the home is from its sensors, with a word for
// how comfortable that is. A card of sensors only has nothing to press.
const props = defineProps<{ card: Card }>()
const hass = useHass()

const thermostat = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const a = computed(() => thermostat.value?.attributes ?? {})
const appUnit = computed(() => hass.config?.unit_system.temperature ?? '°C')
const indoor = computed(() => indoorClimate(props.card, hass.entities, appUnit.value))
const unit = computed(() => (thermostat.value ? appUnit.value : indoor.value.unit))
const numAttr = (k: string): number | null => (typeof a.value[k] === 'number' && Number.isFinite(a.value[k]) ? (a.value[k] as number) : null)

/** The room's temperature: the thermostat's reading, else the sensors'. */
const room = computed(() => (thermostat.value ? (numAttr('current_temperature') ?? indoor.value.temperature) : indoor.value.temperature))
const humidity = computed(() => (thermostat.value ? (numAttr('current_humidity') ?? indoor.value.humidity) : indoor.value.humidity))
const comfort = computed(() => (room.value === null ? null : comfortOf(room.value, comfortRange(props.card, unit.value))))
const word = computed(() => (comfort.value === 'cool' ? t('hc.cool') : comfort.value === 'warm' ? t('hc.warm') : comfort.value ? t('hc.right') : ''))

// ---- the thermostat's target, sent a moment after the last press ----
const step = computed(() => numAttr('target_temp_step') ?? (unit.value === '°F' ? 1 : 0.5))
const min = computed(() => numAttr('min_temp') ?? (unit.value === '°F' ? 45 : 7))
const max = computed(() => numAttr('max_temp') ?? (unit.value === '°F' ? 95 : 35))
const pending = ref<number | null>(null)
const target = computed(() => pending.value ?? numAttr('temperature'))
const off = computed(() => thermostat.value?.state === 'off')
let timer: ReturnType<typeof setTimeout> | undefined
function nudge(dir: 1 | -1) {
  if (target.value === null || !props.card.entity) return
  const next = Math.min(max.value, Math.max(min.value, Math.round((target.value + dir * step.value) / step.value) * step.value))
  pending.value = next
  clearTimeout(timer)
  const id = props.card.entity
  timer = setTimeout(async () => {
    try {
      await hass.callService('climate', 'set_temperature', { temperature: next }, { entity_id: id })
    } catch {
      /* the store shows a toast */
    } finally {
      pending.value = null
    }
  }, 650)
}
onBeforeUnmount(() => clearTimeout(timer))

const MODE_ORDER = ['heat', 'heat_cool', 'auto', 'cool', 'dry', 'fan_only', 'off']
const modes = computed(() => {
  const list = Array.isArray(a.value.hvac_modes) ? a.value.hvac_modes.filter((m): m is string => typeof m === 'string') : []
  return list.sort((x, y) => MODE_ORDER.indexOf(x) - MODE_ORDER.indexOf(y)).slice(0, 5)
})
const modeLabel = (m: string) => (m === 'heat_cool' ? t('hc.mode_auto') : stateWord(m))
// The mode pressed shows it's on its way until the server answers; no other mode starts meanwhile.
const busy = useBusy()
function setMode(m: string) {
  const id = props.card.entity
  if (!id || m === thermostat.value?.state || busy.any.value) return
  void busy.run(m, async () => {
    try {
      await hass.callService('climate', 'set_hvac_mode', { hvac_mode: m }, { entity_id: id })
    } catch {
      /* the store shows a toast */
    }
  })
}

const big = computed(() => (thermostat.value && !off.value && target.value !== null ? target.value : room.value))
const deg = (v: number) => (unit.value === '°F' ? String(Math.round(v)) : formatNumber(Math.round(v * 2) / 2))
const where = computed(() => {
  if (!thermostat.value) return t('hc.indoors')
  const act = String(a.value.hvac_action ?? '')
  return act && act !== 'idle' && act !== 'off' ? stateWord(act) : stateWord(thermostat.value.state)
})
const missing = computed(() => (props.card.entity && !thermostat.value) || (!props.card.entity && !indoor.value.temps.length && !indoor.value.humidities.length))
const title = computed(() => props.card.title || t('hc.title'))
const uid = `hc-${Math.random().toString(36).slice(2, 8)}`
</script>

<template>
  <section class="dcard climate" :aria-labelledby="`${uid}-t`">
    <header class="head">
      <Icon name="thermometer" :size="22" class="ico" />
      <h3 :id="`${uid}-t`" class="name">{{ title }}</h3>
      <span class="where">{{ where }}</span>
    </header>
    <div class="arc" aria-hidden="true"></div>
    <template v-if="!missing">
      <p class="word">{{ word }}</p>
      <p class="big">
        <span class="n">{{ big === null ? '–' : deg(big) }}</span><span class="u">{{ unit }}</span>
        <span v-if="thermostat && !off && target !== null" class="sr">{{ t('hc.target') }}</span>
      </p>
      <div v-if="thermostat" class="controls">
        <div class="target">
          <button class="round" type="button" :disabled="off || target === null || target <= min" :aria-label="t('hc.lower')" @click="nudge(-1)"><Icon name="minus" :size="20" /></button>
          <span class="tl">{{ off ? stateWord('off') : t('hc.target') }}</span>
          <button class="round" type="button" :disabled="off || target === null || target >= max" :aria-label="t('hc.raise')" @click="nudge(1)"><Icon name="plus" :size="20" /></button>
        </div>
        <div v-if="modes.length" class="modes" role="group" :aria-label="t('hc.mode')">
          <button v-for="m in modes" :key="m" type="button" :aria-pressed="thermostat.state === m" :class="{ on: thermostat.state === m }" v-busy="busy.is(m)" @click="setMode(m)">{{ modeLabel(m) }}</button>
        </div>
      </div>
      <ul v-else-if="indoor.temps.length > 1" class="rooms">
        <li v-for="r in indoor.temps.slice(0, 3)" :key="r.id"><span class="rn">{{ r.name }}</span><span class="rv">{{ deg(r.value) }}{{ unit }}</span></li>
      </ul>
      <footer class="foot">
        <span v-if="thermostat && room !== null"><Icon name="thermometer" :size="16" /> {{ t('hc.room', { temp: `${deg(room)}${unit}` }) }}</span>
        <span v-else-if="!thermostat">{{ card.options?.combine === 'first' || indoor.temps.length < 2 ? (indoor.temps[0]?.name ?? '') : t('hc.average', { count: indoor.temps.length }) }}</span>
        <span v-if="humidity !== null" class="hum"><Icon name="droplet" :size="16" /> <span class="sr">{{ t('hc.humidity') }}</span>{{ Math.round(humidity) }}%</span>
      </footer>
    </template>
    <p v-else class="dcard-missing">{{ t('hc.no_reading') }}</p>
  </section>
</template>

<style src="./card.css"></style>
<style scoped>
.climate {
  gap: 6px;
  padding: calc(var(--card-pad, 14px) + 6px);
}
.head {
  display: flex;
  align-items: center;
  gap: 10px;
  color: var(--ink-muted);
}
.ico {
  color: var(--ink-muted);
}
.name {
  font-family: var(--font-display);
  font-size: var(--t-m);
  font-weight: var(--display-weight, 600);
  color: var(--ink);
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.where {
  margin-inline-start: auto;
  font-size: var(--t-s);
  white-space: nowrap;
}
.arc {
  position: absolute;
  z-index: -1;
  inset-inline-end: -38%;
  top: 30%;
  width: 82%;
  aspect-ratio: 1;
  border-radius: 50%;
  border: 1.5px solid color-mix(in oklab, var(--ink) 10%, transparent);
  pointer-events: none;
}
.word {
  margin-top: 18px;
  color: var(--ink-muted);
  font-size: var(--t-m);
}
.big {
  display: flex;
  align-items: flex-start;
  font-family: var(--font-display);
  line-height: 1;
  color: var(--ink);
}
.big .n {
  font-size: clamp(3.4rem, 7vw, 5.4rem);
  /* Big numbers read lighter than the theme's headings. */
  font-weight: max(300, calc(var(--display-weight, 650) - 200));
  letter-spacing: -0.04em;
  font-variant-numeric: tabular-nums;
}
.big .u {
  margin-top: 0.3em;
  margin-inline-start: 2px;
  font-size: var(--t-xl);
  color: var(--ink-muted);
}
.controls {
  display: grid;
  gap: 18px;
  margin-top: auto;
}
.target {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.tl {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.round {
  display: grid;
  place-items: center;
  width: 48px;
  height: 48px;
  border-radius: 50%;
  background: var(--bg);
  color: var(--ink);
  border: 1px solid color-mix(in oklab, var(--ink) 10%, transparent);
  transition: transform 160ms var(--ease-spring), background-color 160ms;
}
.round:hover:not(:disabled) {
  background: color-mix(in oklab, var(--accent) 10%, var(--bg));
}
.round:active:not(:disabled) {
  transform: scale(0.94);
}
.round:disabled {
  opacity: 0.45;
}
.modes {
  display: flex;
  gap: 4px;
  padding: 5px;
  border-radius: var(--radius-m);
  background: color-mix(in oklab, var(--ink) 7%, var(--surface));
}
.modes button {
  flex: 1;
  min-height: 40px;
  padding: 0 6px;
  border-radius: calc(var(--radius-m) - 4px);
  color: var(--ink-muted);
  font-size: var(--t-s);
  white-space: nowrap;
  transition: background-color 160ms, color 160ms;
}
.modes button:hover {
  color: var(--ink);
}
.modes button.on {
  background: var(--bg);
  color: var(--ink);
  font-weight: var(--weight-strong);
  box-shadow: 0 1px 3px color-mix(in oklab, var(--ink) 12%, transparent);
}
.rooms {
  display: grid;
  gap: 6px;
  margin-top: auto;
  list-style: none;
  padding: 0;
  font-size: var(--t-s);
}
.rooms li {
  display: flex;
  justify-content: space-between;
  gap: 10px;
  color: var(--ink-muted);
}
.rn {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.rv {
  color: var(--ink);
  font-variant-numeric: tabular-nums;
}
.foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-top: 14px;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.rooms + .foot,
.controls + .foot {
  margin-top: 14px;
}
.big + .foot {
  margin-top: auto;
}
.foot span {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.hum {
  margin-inline-start: auto;
}
.sr {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}
</style>
