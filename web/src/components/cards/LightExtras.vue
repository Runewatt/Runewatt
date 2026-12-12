<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { colorChannels, colorData, colorMode, lightHex, lightModes } from '@/utils/light'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
const busy = ref(false)
const modes = computed(() => lightModes(props.entity))
const mode = computed(() => colorMode(props.entity))
const a = computed(() => props.entity.attributes)
const disabled = computed(() => busy.value || props.entity.state === 'unavailable' || !!hass.stale)
const finite = (v: unknown, fallback: number) => typeof v === 'number' && Number.isFinite(v) ? v : fallback
const min = computed(() => Math.max(1, finite(a.value.min_color_temp_kelvin, 2000)))
const max = computed(() => Math.max(min.value, finite(a.value.max_color_temp_kelvin, 6500)))
const effects = computed(() => Number(a.value.supported_features) & 4 && Array.isArray(a.value.effect_list) ? a.value.effect_list.filter((s): s is string => typeof s === 'string') : [])
const whiteChannels = computed(() => mode.value === 'rgbw' ? [3] : mode.value === 'rgbww' ? [3, 4] : [])
const hex = ref('#ffffff'), temperature = ref(2700), white = ref(255), effect = ref(''), channels = ref<number[]>([])
function reset() {
  hex.value = lightHex(props.entity)
  temperature.value = Math.min(max.value, Math.max(min.value, finite(a.value.color_temp_kelvin, 2700)))
  white.value = Math.min(255, Math.max(1, finite(a.value.brightness, 255)))
  effect.value = typeof a.value.effect === 'string' ? a.value.effect : ''
  channels.value = mode.value ? [...(colorChannels(props.entity, mode.value) ?? [255, 255, 255, 0, 0])] : []
}
watch(() => props.entity, reset, { immediate: true, deep: true })
async function send(data: Record<string, unknown> | undefined) {
  if (disabled.value || !data) return
  busy.value = true
  try { await hass.callService('light', 'turn_on', data, { entity_id: props.entity.entity_id }) }
  catch { /* callService presents the error; never repeat a device command automatically. */ }
  finally { busy.value = false; reset() }
}
function setChannel(index: number, event: Event) {
  if (!mode.value) return
  const next = [...channels.value.slice(0, mode.value === 'rgbw' ? 4 : 5)]
  next[index] = Number((event.target as HTMLInputElement).value)
  void send({ [`${mode.value}_color`]: next })
}
</script>

<template>
  <fieldset v-if="mode || modes.includes('color_temp') || modes.includes('white') || effects.length" class="light-extras xtras" :disabled="disabled">
    <legend class="sr-only">{{ t('light.controls') }}</legend>
    <label v-if="mode" class="color-row">
      <span>{{ t('light.color') }}</span>
      <input v-model="hex" type="color" @change="send(colorData(entity, hex))" />
    </label>
    <label v-if="modes.includes('color_temp')" class="group">
      <span>{{ t('light.temperature') }} <output>{{ temperature }} K</output></span>
      <input v-model.number="temperature" type="range" class="range" :min="min" :max="max" step="1" :aria-valuetext="`${temperature} K`" @change="send({ color_temp_kelvin: temperature })" />
    </label>
    <label v-for="index in whiteChannels" :key="index" class="group">
      <span>{{ t(mode === 'rgbw' ? 'light.white' : index === 3 ? 'light.cool_white' : 'light.warm_white') }}</span>
      <input v-model.number="channels[index]" type="range" class="range" min="0" max="255" step="1" @change="setChannel(index, $event)" />
    </label>
    <label v-if="modes.includes('white')" class="group">
      <span>{{ t('light.white') }}</span>
      <input v-model.number="white" type="range" class="range" min="1" max="255" step="1" @change="send({ white })" />
    </label>
    <label v-if="effects.length" class="group">
      <span>{{ t('light.effect') }}</span>
      <select v-model="effect" @change="send({ effect })">
        <option value="" disabled>{{ t('light.choose_effect') }}</option>
        <option v-for="value in effects" :key="value" :value="value">{{ value }}</option>
      </select>
    </label>
  </fieldset>
</template>

<style scoped>
.light-extras { border: 0; padding-inline: 0; margin-inline: 0; min-width: 0; display: grid; gap: 16px; }
.group { display: grid; gap: 8px; min-width: 0; }
.group > span, .color-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
output { color: var(--ink-muted); font-variant-numeric: tabular-nums; }
input[type="color"] { width: 64px; height: 40px; padding: 3px; border: 1px solid var(--line); border-radius: var(--radius-s); background: var(--surface); cursor: pointer; }
select, input[type="range"] { width: 100%; min-width: 0; max-width: 100%; }
select { padding: 8px; }
fieldset:disabled { opacity: 0.6; }
</style>
