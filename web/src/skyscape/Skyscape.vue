<script setup lang="ts">
// The `skyscape` backdrop: the live sky over the home, behind everything. WebGPU where the
// browser has it (driver.ts), else a gradient for the hour and the weather. It never takes the
// pointer and is hidden from assistive tech: it's scenery.
import { computed, onBeforeUnmount, ref, shallowRef, watch } from 'vue'
import { SkyDriver } from './driver'
import { SkyRenderer } from './renderer'
import { buildScene, fallbackArt } from './scene'
import { previewTime, skyPreview, skyStatus } from './preview'
import { useSkyInputs } from './inputs'
import { loadSkyline } from './skyline'
import { useHass } from '@/stores/hass'

const { tz, place, weather, colors, active } = useSkyInputs()
const canvas = ref<HTMLCanvasElement | null>(null)
const drawn = ref(false)
const gradient = ref(false)
const driver = shallowRef<SkyDriver | null>(null)
const hass = useHass()

/** Hand the real land around the home to the sky, once it's known. */
async function landFor(d: SkyDriver) {
  const p = place.value
  const conn = hass.conn
  if (p.guessed || !conn) {
    skyStatus.land = 'made'
    d.setSkyline(null)
    return
  }
  const { heights, source } = await loadSkyline(conn, p.lat, p.lon)
  if (driver.value !== d) return
  skyStatus.land = source
  d.setSkyline(heights)
}
const clock = ref(Date.now())
let clockTimer = 0
let starting = 0
let losses = 0

const time = () => previewTime(Date.now(), skyPreview.hour, tz.value)

/** The gradient, while WebGPU starts and where there's none. */
const art = computed(() => {
  // Hidden under the live sky once it's drawn: not worth recomputing then.
  if (drawn.value && !gradient.value) return 'none'
  void clock.value
  const s = buildScene({ time: time(), lat: place.value.lat, lon: place.value.lon, weather: weather.value })
  const aspect = typeof window === 'undefined' ? 1.6 : window.innerWidth / Math.max(window.innerHeight, 1)
  return fallbackArt(s, colors.value, aspect)
})

function stopDriver() {
  driver.value?.stop()
  driver.value = null
}

async function start() {
  const run = ++starting
  drawn.value = false
  gradient.value = false
  const el = canvas.value
  const hdr = matchMedia('(dynamic-range: high)').matches
  const renderer = el ? await SkyRenderer.create(el, hdr) : null
  if (run !== starting) {
    renderer?.destroy()
    return
  }
  if (!renderer || !el) {
    gradient.value = true
    skyStatus.mode = 'gradient'
    skyStatus.hdr = false
    return
  }
  const d = new SkyDriver(
    renderer,
    el,
    () => ({ lat: place.value.lat, lon: place.value.lon, time: time(), weather: weather.value, preview: skyPreview.weather !== null || skyPreview.custom !== null || skyPreview.hour !== null, colors: colors.value }),
    () => {
      // The GPU went away (a driver reset, or the tab was in the background too long): try again (twice at most), then settle for the gradient.
      renderer.destroy()
      driver.value = null
      gradient.value = true
      skyStatus.mode = 'gradient'
      if (run === starting && ++losses <= 2) setTimeout(() => { if (run === starting && active.value) void start() }, 2000)
    },
  )
  driver.value = d
  d.start()
  void landFor(d)
  skyStatus.mode = 'webgpu'
  skyStatus.hdr = renderer.hdr
  skyStatus.still = d.isStill
  requestAnimationFrame(() => requestAnimationFrame(() => (drawn.value = true)))
}

watch(active, (on) => {
  if (on) {
    clockTimer = window.setInterval(() => (clock.value = Date.now()), 60_000)
    // The canvas appears with the component's next render.
    requestAnimationFrame(() => void start())
  } else {
    starting++
    stopDriver()
    clearInterval(clockTimer)
    skyStatus.mode = 'off'
  }
}, { immediate: true })

// Draw changes at once (most matter in still mode, where frames are a minute apart).
watch([weather, colors, () => skyPreview.hour, () => skyPreview.weather, place], () => {
  clock.value = Date.now()
  driver.value?.poke()
}, { deep: true })
watch(colors, () => driver.value?.restyled())
watch(() => [place.value.lat, place.value.lon, place.value.guessed, !!hass.conn], () => {
  if (driver.value) void landFor(driver.value)
})

const reduced = typeof matchMedia === 'undefined' ? null : matchMedia('(prefers-reduced-motion: reduce)')
const onMotion = () => (skyStatus.still = !!reduced?.matches)
reduced?.addEventListener('change', onMotion)
onMotion()

onBeforeUnmount(() => {
  starting++
  stopDriver()
  clearInterval(clockTimer)
  reduced?.removeEventListener('change', onMotion)
  skyStatus.mode = 'off'
})
</script>

<template>
  <div v-if="active" class="skyscape" aria-hidden="true">
    <div class="sky-gradient" :style="{ backgroundImage: art }"></div>
    <canvas v-if="!gradient" ref="canvas" class="sky-canvas" :class="{ drawn }"></canvas>
  </div>
</template>

<style scoped>
.skyscape,
.sky-gradient,
.sky-canvas {
  position: fixed;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
}
.skyscape {
  /* Over the page's own backdrop (body::before), under everything else. */
  z-index: -1;
}
.sky-gradient {
  background-color: var(--bg);
  transition: background-image 2s;
}
.sky-canvas {
  display: block;
  opacity: 0;
  transition: opacity 1.2s ease;
}
.sky-canvas.drawn {
  opacity: 1;
}
@media (prefers-reduced-motion: reduce) {
  .sky-canvas {
    transition: none;
  }
}
</style>
