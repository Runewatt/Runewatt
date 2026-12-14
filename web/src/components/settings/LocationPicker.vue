<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import type { Map, Marker } from 'leaflet'
import type { GeoJsonObject } from 'geojson'
import countries from '@/maps/countries.json'
import cities from '@/maps/cities.json'
import 'leaflet/dist/leaflet.css'
import { t } from '@/i18n'
import { formatCoordinates } from '@/settings/coordinates'
import { vBusy } from '@/composables/busy'

const props = defineProps<{ home: { latitude: number; longitude: number } | null; busy: boolean; saving?: boolean }>()
const emit = defineEmits<{ save: [coordinates: string]; close: [] }>()
const ground = ref<HTMLElement | null>(null)
const selected = ref<[number, number] | null>(props.home ? [props.home.latitude, props.home.longitude] : null)
const coordinates = computed(() => selected.value ? formatCoordinates(...selected.value) : '')
const search = ref('')
const matches = computed(() => {
  const normalize = (text: string) => text.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLocaleLowerCase()
  const query = normalize(search.value.trim())
  return query.length < 2 ? [] : cities.filter((city) => normalize(`${city.name} ${city.country}`).includes(query)).slice(0, 8)
})
function chooseCity(city: typeof cities[number]) {
  if (props.busy) return
  selectPoint?.(city.lat, city.lon)
  map?.setView([city.lat, city.lon], 5)
  search.value = ''
}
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
    map = L.map(ground.value, { scrollWheelZoom: false, minZoom: 1, maxZoom: 7,
      maxBounds: [[-85, -180], [85, 180]], maxBoundsViscosity: 1,
      zoomControl: false }).setView(selected.value ?? [20, 0], selected.value ? 5 : 1)
    L.control.zoom({ zoomInTitle: t('lp.zoom_in'), zoomOutTitle: t('lp.zoom_out') }).addTo(map)
    // Geometry ships in the app bundle. No tiles, geocoder, or remote map requests.
    L.geoJSON(countries as unknown as GeoJsonObject, {
      style: { renderer: new L.SVG(), className: 'offline-land', weight: 1, fillOpacity: 1 },
      onEachFeature(feature, layer) {
        const label = document.createElement('span')
        label.textContent = String(feature.properties?.name ?? '')
        layer.bindTooltip(label, { sticky: true })
      },
    }).addTo(map)
    map.attributionControl.setPrefix(false)
    map.attributionControl.addAttribution('Natural Earth · Public domain')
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
    <label class="field">
      <span>{{ t('lp.city_search') }}</span>
      <input v-model="search" type="search" class="input" :disabled="busy || !ready" autocomplete="off" data-1p-ignore :placeholder="t('lp.city_placeholder')" />
    </label>
    <ul v-if="matches.length" class="city-results">
      <li v-for="city in matches" :key="`${city.name}-${city.lat}-${city.lon}`"><button type="button" :disabled="busy" @click="chooseCity(city)"><strong>{{ city.name }}</strong><span>{{ city.country }}</span></button></li>
    </ul>
    <p v-else-if="search.trim().length >= 2" class="hint" role="status">{{ t('lp.city_no_match') }}</p>
    <div ref="ground" class="ground" role="region" :aria-label="t('lp.pick_map')" />
    <p v-if="failed" class="hint" role="status">{{ t('lp.map_failed') }}</p>
    <output class="coordinates" aria-live="polite">{{ coordinates || t('lp.pick_point') }}</output>
    <div class="actions">
      <button class="btn" type="button" :disabled="busy || !ready" @click="useCenter">{{ t('lp.use_center') }}</button>
      <button v-busy="saving" class="btn btn-primary" type="button" :disabled="(busy && !saving) || !selected || !ready" data-testid="save-map-location" @click="emit('save', coordinates)">{{ t('lp.save_map') }}</button>
      <button class="btn btn-ghost" type="button" :disabled="busy" @click="emit('close')">{{ t('gen.cancel') }}</button>
    </div>
  </div>
</template>

<style scoped>
.picker { display: grid; gap: 12px; margin-top: 16px; min-width: 0; }
.hint { margin: 0; color: var(--ink-muted); font-size: var(--t-s); }
.ground { height: clamp(260px, 45vh, 420px); border-radius: var(--radius-m); isolation: isolate; z-index: 0; background: var(--surface-2); }
.coordinates { font-variant-numeric: tabular-nums; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
.ground :deep(.home-pin) { border: 3px solid white; border-radius: 50%; background: var(--accent, #bd5637); box-shadow: 0 2px 8px #0007; }
.ground :deep(.home-pin span) { display: block; width: 6px; height: 6px; margin: 8px; border-radius: 50%; background: white; }
.ground :deep(.leaflet-control-attribution) { font-size: 11px; color: #333; }
</style>

<style scoped>
.ground :deep(.offline-land) { fill: var(--surface-solid); stroke: var(--ink-muted); }
.ground :deep(.leaflet-control-attribution), .ground :deep(.leaflet-bar a), .ground :deep(.leaflet-tooltip) { background: var(--surface-solid); color: var(--ink); border-color: var(--control-line); }
.city-results { list-style: none; margin: 0; padding: 4px; border: 1px solid var(--control-line); border-radius: var(--radius-s); background: var(--surface-solid); }
.city-results button { display: flex; gap: 12px; justify-content: space-between; width: 100%; padding: 10px; text-align: left; }
.city-results button:hover { background: var(--surface-2); }
.city-results span { color: var(--ink-muted); }
</style>
