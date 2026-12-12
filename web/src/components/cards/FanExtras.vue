<script setup lang="ts">
// The rest of a fan, under its card in the details sheet: its speeds by number when it has a
// few (a ceiling fan's 1 to 6), which way it turns, whether it sweeps, and its modes. Each shows
// only when the fan says it can (supported_features).
import { computed, ref } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import NewPip from '../NewPip.vue'
import { useHass } from '@/stores/hass'
import { cap, stateWord } from '@/utils/entity'
import { FAN, fanCan, fanPct, fanSpeeds, speedOf } from '@/utils/fan'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
const busy = ref(false)
const disabled = computed(() => busy.value || props.entity.state === 'unavailable' || !!hass.stale)

const a = computed(() => props.entity.attributes)
const can = (bit: number) => fanCan(props.entity, bit)
const speeds = computed(() => (can(FAN.SET_SPEED) ? fanSpeeds(props.entity) : null))
const speed = computed(() => props.entity.state !== 'off' && typeof a.value.percentage !== 'number' ? null : speeds.value ? speedOf(fanPct(props.entity), speeds.value) : 0)
const direction = computed(() => can(FAN.DIRECTION))
const oscillate = computed(() => can(FAN.OSCILLATE))
const presets = computed(() => (can(FAN.PRESET_MODE) && Array.isArray(a.value.preset_modes) ? a.value.preset_modes.map(String) : []))
const word = (o: string) => (/^[a-z0-9_]+$/.test(o) ? cap(o.replace(/_/g, ' ')) : o)
const any = computed(() => !!speeds.value || direction.value || oscillate.value || presets.value.length > 0)

const target = () => ({ entity_id: props.entity.entity_id })
const optimistic = (state: string, attributes: Record<string, unknown>) => ({
  optimistic: { entity_id: props.entity.entity_id, state, attributes: { ...a.value, ...attributes } },
})
async function call(svc: string, data: Record<string, unknown> | undefined, opts: ReturnType<typeof optimistic>) {
  if (disabled.value) return
  busy.value = true
  try { await hass.callService('fan', svc, data, target(), opts) }
  catch { /* callService presents the error; do not retry automatically. */ }
  finally { busy.value = false }
}

function setSpeed(n: number) {
  if (n === 0) return void call('turn_off', undefined, optimistic('off', { percentage: 0 }))
  // Stay inside the speed's band: rounding 2/3 up to 67 asks a three-speed fan for speed 3.
  const pct = Math.floor((n / speeds.value!) * 100)
  void call('set_percentage', { percentage: pct }, optimistic('on', { percentage: pct }))
}
function setDirection(d: 'forward' | 'reverse') {
  void call('set_direction', { direction: d }, optimistic(props.entity.state, { direction: d }))
}
function toggleOscillate() {
  const next = !a.value.oscillating
  void call('oscillate', { oscillating: next }, optimistic(props.entity.state, { oscillating: next }))
}
function setPreset(p: string) {
  void call('set_preset_mode', { preset_mode: p }, optimistic(props.entity.state, { preset_mode: p }))
}
</script>

<template>
  <fieldset v-if="any" class="fx xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('dt.details', { name: String(a.friendly_name ?? entity.entity_id) }) }}</legend>
    <div v-if="speeds" class="group">
      <h4 id="fx-speed">{{ t('dt.speed') }}<NewPip id="more-controls" /></h4>
      <div class="row speeds" role="radiogroup" v-roving.manual aria-labelledby="fx-speed">
        <button class="chip" type="button" role="radio" :aria-checked="speed === 0" @click="setSpeed(0)">{{ stateWord('off') }}</button>
        <button v-for="n in speeds" :key="n" class="chip num" type="button" role="radio" :aria-checked="speed === n" :aria-label="t('dt.speed_n', { n })" @click="setSpeed(n)">{{ n }}</button>
      </div>
    </div>
    <div v-if="direction" class="group">
      <h4 id="fx-direction">{{ t('dt.direction') }}</h4>
      <div class="row" role="radiogroup" v-roving.manual aria-labelledby="fx-direction">
        <button class="chip" type="button" role="radio" :aria-checked="a.direction === 'forward'" @click="setDirection('forward')"><Icon name="mdi:rotate-left" :size="16" />{{ t('dt.forward') }}</button>
        <button class="chip" type="button" role="radio" :aria-checked="a.direction === 'reverse'" @click="setDirection('reverse')"><Icon name="mdi:rotate-right" :size="16" />{{ t('dt.reverse') }}</button>
      </div>
    </div>
    <div v-if="oscillate" class="row">
      <button class="chip" type="button" :aria-pressed="!!a.oscillating" @click="toggleOscillate"><Icon name="mdi:arrow-oscillating" :size="16" />{{ t('dt.oscillate') }}</button>
    </div>
    <div v-if="presets.length" class="group">
      <h4 id="fx-preset">{{ t('dt.preset') }}</h4>
      <div class="row" role="radiogroup" v-roving.manual aria-labelledby="fx-preset">
        <button v-for="p in presets" :key="p" class="chip" type="button" role="radio" :aria-checked="p === a.preset_mode" @click="setPreset(p)">{{ word(p) }}</button>
      </div>
    </div>
  </fieldset>
</template>

<style scoped>
.fx { border: 0; padding-inline: 0; margin-inline: 0; min-width: 0; }
.fx:disabled { opacity: 0.6; }
.chip.num {
  min-width: 40px;
  justify-content: center;
  font-variant-numeric: tabular-nums;
}
</style>
