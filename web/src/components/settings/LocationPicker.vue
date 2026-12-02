<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import type { Map, Marker } from 'leaflet'
import 'leaflet/dist/leaflet.css'
import { t } from '@/i18n'
import { formatCoordinates } from '@/settings/coordinates'

const props = defineProps<{ home: { latitude: number; longitude: number } | null; busy: boolean }>()
const emit = defineEmits<{ save: [coordinates: string]; close: [] }>()
const ground = ref<HTMLElement | null>(null)
const selected = ref<[number, number] | null>(props.home ? [props.home.latitude, props.home.longitude] : null)
const coordinates = computed(() => selected.value ? formatCoordinates(...selected.value) : '')
const failed = ref(false)
const ready = ref(false)
let map: Map | undefined
let marker: Marker | undefined
let disposed = false
let resize: ResizeObserver | undefined
let selectPoint: ((lat: number, lng: number) => void) | undefined

onMounted(async () => {
  try {
    const L = await import('leaflet')
    if (disposed || !ground.value) return
    map = L.map(ground.value, { scrollWheelZoom: false, worldCopyJump: true, minZoom: 2, maxZoom: 19,
      zoomControl: false }).setView(selected.value ?? [20, 0], selected.value ? 12 : 2)
    L.control.zoom({ zoomInTitle: t('lp.zoom_in'), zoomOutTitle: t('lp.zoom_out') }).addTo(map)
    L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', {
      maxZoom: 19,
      // Override the app's no-referrer only for these public map images (OSM's tile policy).
      referrerPolicy: 'strict-origin-when-cross-origin',
      attribution: '&copy; <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener noreferrer">OpenStreetMap</a> contributors',
    }).on('tileerror', () => { failed.value = true }).addTo(map)
    const icon = L.divIcon({ className: 'home-pin', html: '<span></span>', iconSize: [28, 28], iconAnchor: [14, 14] })
    selectPoint = (lat, lng) => {
      if (!map || props.busy) return
      // Wrap repeated world copies into valid coordinates, and keep poles in range.
      const round = (n: number) => Math.round(n * 1e7) / 1e7
      selected.value = [round(Math.max(-90, Math.min(90, lat))), round(((lng + 180) % 360 + 360) % 360 - 180)]
      if (marker) marker.setLatLng(selected.value)
      else {
        marker = L.marker(selected.value, { icon, draggable: true, title: t('lp.pin'), alt: t('lp.pin') }).addTo(map)
        marker.on('dragend', () => {
          const p = marker!.getLatLng()
          selectPoint?.(p.lat, p.lng)
        })
      }
    }
    map.on('click', (e) => selectPoint?.(e.latlng.lat, e.latlng.lng))
    if (selected.value) selectPoint(...selected.value)
    if (typeof ResizeObserver !== 'undefined') {
      resize = new ResizeObserver(() => map?.invalidateSize())
      resize.observe(ground.value)
    }
    ready.value = true
  } catch {
    if (!disposed) failed.value = true
  }
})
function useCenter() {
  const point = map?.getCenter()
  if (point) selectPoint?.(point.lat, point.lng)
}
onBeforeUnmount(() => {
  disposed = true
  resize?.disconnect()
  map?.remove()
})
</script>

<template>
  <div class="picker" data-testid="location-picker">
    <p class="hint">{{ t('lp.pick_hint') }}</p>
    <div ref="ground" class="ground" role="region" :aria-label="t('lp.pick_map')" />
    <p v-if="failed" class="hint" role="status">{{ t('lp.map_failed') }}</p>
    <output class="coordinates" aria-live="polite">{{ coordinates || t('lp.pick_point') }}</output>
    <div class="actions">
      <button class="btn" type="button" :disabled="busy || !ready" @click="useCenter">{{ t('lp.use_center') }}</button>
      <button class="btn btn-primary" type="button" :disabled="busy || !selected || !ready" data-testid="save-map-location" @click="emit('save', coordinates)">{{ t(busy ? 'lp.saving_map' : 'lp.save_map') }}</button>
      <button class="btn btn-ghost" type="button" :disabled="busy" @click="emit('close')">{{ t('gen.cancel') }}</button>
    </div>
  </div>
</template>

<style scoped>
.picker { display: grid; gap: 12px; margin-top: 16px; min-width: 0; }
.hint { margin: 0; color: var(--ink-muted); font-size: var(--t-s); }
.ground { height: clamp(260px, 45vh, 420px); border-radius: var(--radius-m); isolation: isolate; z-index: 0; background: #dbe8ec; }
.coordinates { font-variant-numeric: tabular-nums; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
.ground :deep(.home-pin) { border: 3px solid white; border-radius: 50%; background: var(--accent, #bd5637); box-shadow: 0 2px 8px #0007; }
.ground :deep(.home-pin span) { display: block; width: 6px; height: 6px; margin: 8px; border-radius: 50%; background: white; }
.ground :deep(.leaflet-control-attribution) { font-size: 11px; color: #333; }
</style>
