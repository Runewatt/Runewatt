<script setup lang="ts">
// Settings › Appearance, with a Skyscape theme on: try the sky in other weather and at other
// hours, and see what it's drawing from.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { IconName } from '@/components/icons'
import NewPip from '@/components/NewPip.vue'
import { t, type Key } from '@/i18n'
import { vRoving } from '@/composables/roving'
import { DAY_SPEED, hourIn, previewTime, skyPreview, skyStatus } from './preview'
import { sunPosition } from './sky'
import { useSkyInputs } from './inputs'
import type { PreviewWeather } from './weather'

const { tz, place, weatherEntity, active } = useSkyInputs()

const WEATHERS: { id: PreviewWeather | null; label: Key; icon: IconName }[] = [
  { id: null, label: 'sky.live', icon: 'home' },
  { id: 'clear', label: 'wx.clear_night', icon: 'sun' },
  { id: 'partly', label: 'wx.partlycloudy', icon: 'cloud' },
  { id: 'cloudy', label: 'wx.cloudy', icon: 'cloud' },
  { id: 'showers', label: 'sky.showers', icon: 'droplet' },
  { id: 'rain', label: 'wx.rainy', icon: 'droplet' },
  { id: 'storm', label: 'wx.lightning_rainy', icon: 'bolt' },
  { id: 'snow', label: 'wx.snowy', icon: 'snow' },
  { id: 'fog', label: 'wx.fog', icon: 'eye-off' },
]

const now = ref(Date.now())
const tick = window.setInterval(() => (now.value = Date.now()), 30_000)
const hour = computed(() => skyPreview.hour ?? hourIn(now.value, tz.value))
const hourLabel = computed(() => {
  const h = Math.floor(hour.value) % 24
  const m = Math.floor((hour.value % 1) * 60)
  return new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit', timeZone: 'UTC' }).format(Date.UTC(2000, 0, 1, h, m))
})
const sunNow = computed(() => sunPosition(previewTime(now.value, skyPreview.hour, tz.value), place.value.lat, place.value.lon).elevation)

const status = computed(() => {
  const out: string[] = []
  if (skyStatus.mode === 'webgpu') out.push(t(skyStatus.hdr ? 'sky.mode_hdr' : 'sky.mode_webgpu'))
  else if (skyStatus.mode === 'gradient') out.push(t('sky.mode_gradient'))
  if (skyStatus.still) out.push(t('sky.still'))
  const deg = Math.round(Math.abs(sunNow.value))
  out.push(t(sunNow.value >= 0 ? 'sky.sun_up' : 'sky.sun_down', { deg }))
  const e = weatherEntity.value
  out.push(e ? t('sky.weather_from', { name: String(e.attributes.friendly_name ?? e.entity_id) }) : t('sky.no_weather'))
  if (place.value.guessed) out.push(t('sky.no_place'))
  if (skyStatus.mode === 'webgpu' && skyStatus.land === 'real') out.push(t('sky.land_real'))
  else if (skyStatus.mode === 'webgpu' && skyStatus.land === 'off') out.push(t('sky.land_off', { section: t('ssec.maps_and_places') }))
  return out.join(' ')
})

function setHour(e: Event) {
  skyPreview.hour = Number((e.target as HTMLInputElement).value)
}

// Play a day: a home hour every couple of seconds, round from now (or the hour showing).
let raf = 0
let last = 0
function step(ms: number) {
  const dt = last ? Math.min(ms - last, 100) / 1000 : 0
  last = ms
  skyPreview.hour = ((skyPreview.hour ?? hour.value) + dt * DAY_SPEED) % 24
  raf = requestAnimationFrame(step)
}
watch(() => skyPreview.playing, (on) => {
  cancelAnimationFrame(raf)
  last = 0
  if (on) raf = requestAnimationFrame(step)
}, { immediate: true })

onBeforeUnmount(() => {
  clearInterval(tick)
  cancelAnimationFrame(raf)
  skyPreview.playing = false
})
</script>

<template>
  <section v-if="active" class="sky" aria-labelledby="sky-h" data-testid="sky-preview">
    <h2 id="sky-h">{{ t('sky.title') }}<NewPip :ids="['skyscape', 'real-hills']" /></h2>
    <p class="hint">{{ t('sky.hint') }}</p>

    <div class="sky-row">
      <span class="sky-label" id="sky-weather">{{ t('sky.weather') }}</span>
      <div class="chips" role="radiogroup" v-roving aria-labelledby="sky-weather">
        <button v-for="w in WEATHERS" :key="w.id ?? 'live'" type="button" role="radio" class="chip"
          :aria-checked="skyPreview.weather === w.id" :data-testid="`sky-${w.id ?? 'live'}`" @click="skyPreview.weather = w.id">
          <Icon :name="w.icon" :size="16" />{{ t(w.label) }}
        </button>
      </div>
    </div>

    <div class="sky-row">
      <label class="sky-label" for="sky-hour">{{ t('sky.time') }}</label>
      <div class="time">
        <input id="sky-hour" class="range" type="range" min="0" max="24" step="0.25" :value="hour" :style="{ '--pct': `${(hour / 24) * 100}%` }" :aria-valuetext="hourLabel" @input="setHour" />
        <output for="sky-hour" class="clock">{{ hourLabel }}</output>
        <button class="btn btn-small" type="button" :aria-pressed="skyPreview.playing" @click="skyPreview.playing = !skyPreview.playing">
          <Icon :name="skyPreview.playing ? 'pause' : 'play'" :size="16" />{{ t(skyPreview.playing ? 'sky.stop' : 'sky.play') }}
        </button>
        <button class="btn btn-small btn-ghost" type="button" :disabled="skyPreview.hour === null" @click="skyPreview.playing = false; skyPreview.hour = null">
          <Icon name="clock" :size="16" />{{ t('sky.now') }}
        </button>
      </div>
    </div>
    <p class="hint" aria-live="polite">{{ status }}</p>
  </section>
</template>

<style scoped>
.sky {
  display: grid;
  gap: 14px;
}
h2 {
  font-size: var(--t-xl);
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
  max-width: 64ch;
}
.sky-row {
  display: grid;
  gap: 8px;
}
.sky-label {
  font-weight: 600;
  font-size: var(--t-s);
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 36px;
  padding: 6px 14px;
  border-radius: var(--radius-pill);
  border: 1px solid var(--line);
  background: var(--surface);
  color: var(--ink);
  font: inherit;
  font-size: var(--t-s);
  cursor: pointer;
}
.chip[aria-checked='true'] {
  background: var(--selection);
  color: var(--selection-ink);
  border-color: var(--selection);
}
.chip:focus-visible {
  outline: 2px solid var(--focus);
  outline-offset: 2px;
}
.time {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px 14px;
}
.range {
  flex: 1 1 240px;
  max-width: 420px;
}
.clock {
  min-width: 6ch;
  font-variant-numeric: tabular-nums;
}
</style>
