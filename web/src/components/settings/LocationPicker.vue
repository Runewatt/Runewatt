<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { Coords, DoneCallback, GeoJSON as GeoLayer, Map, Marker } from 'leaflet'
import type { GeoJsonObject } from 'geojson'
import countries from '@/maps/countries.json'
import cities from '@/maps/cities.json'
import 'leaflet/dist/leaflet.css'
import { locale, t } from '@/i18n'
import { formatCoordinates } from '@/settings/coordinates'
import { vBusy } from '@/composables/busy'
import { MIN_ONLINE_QUERY, SEARCH_PAUSE_MS, fetchTile, lookupError, placeAt, searchPlaces, type Place } from '@/settings/geo'
import { useHass } from '@/stores/hass'

const props = defineProps<{
  home: { latitude: number; longitude: number } | null
  busy: boolean
  saving?: boolean
  /** Look up places and show street map tiles through the server (Settings › Local network). */
  online?: boolean
}>()
const emit = defineEmits<{ save: [coordinates: string]; close: [] }>()
const hass = useHass()
const ground = ref<HTMLElement | null>(null)
const wrap = ref<HTMLElement | null>(null)
const selected = ref<[number, number] | null>(props.home ? [props.home.latitude, props.home.longitude] : null)
const coordinates = computed(() => selected.value ? formatCoordinates(...selected.value) : '')

/** The deepest zoom of the built-in world map, and of the street map. */
const OFFLINE_MAX_ZOOM = 7
const STREET_MAX_ZOOM = 19
/** Where a chosen place or a saved home opens, on each map. */
const OFFLINE_PLACE_ZOOM = 5
const STREET_PLACE_ZOOM = 17
/** Tiles that fail before any loads, or in a row, before going back to the built-in map. */
const TILE_FAILURES = 4

// ---------------------------------------------------------------- search
const search = ref('')
const normalize = (text: string) => text.normalize('NFD').replace(/[̀-ͯ]/g, '').toLocaleLowerCase()
/** The bundled major cities: instant, and work offline. */
const matches = computed(() => {
  const query = normalize(search.value.trim())
  return query.length < 2 ? [] : cities.filter((city) => normalize(`${city.name} ${city.country}`).includes(query)).slice(0, props.online ? 4 : 8)
})
/** OpenStreetMap's answer for `asked`, when it came. */
const found = ref<Place[] | null>(null)
const asked = ref('')
const looking = ref(false)
const lookupFailed = ref<string | null>(null)
let searchTimer: ReturnType<typeof setTimeout> | undefined
let searchSeq = 0
const query = computed(() => search.value.trim().replace(/\s+/g, ' '))
const canAsk = computed(() => !!props.online && query.value.length >= MIN_ONLINE_QUERY)
const showOnline = computed(() => canAsk.value && (looking.value || !!lookupFailed.value || (found.value !== null && asked.value === query.value)))

async function lookUp(q: string) {
  clearTimeout(searchTimer)
  const conn = hass.conn
  if (!props.online || !conn || q.length < MIN_ONLINE_QUERY || (q === asked.value && (found.value || looking.value))) return
  const seq = ++searchSeq
  asked.value = q
  looking.value = true
  lookupFailed.value = null
  try {
    const places = await searchPlaces(conn, q, locale.value)
    if (seq === searchSeq) found.value = places
  } catch (e) {
    if (seq === searchSeq) {
      found.value = null
      lookupFailed.value = lookupError(e)
    }
  } finally {
    if (seq === searchSeq) looking.value = false
  }
}
// Online search waits for a pause in typing (or Enter), never a request per keystroke.
watch(query, (q) => {
  clearTimeout(searchTimer)
  if (q !== asked.value) {
    searchSeq++
    looking.value = false
    found.value = null
    lookupFailed.value = null
    asked.value = ''
  }
  if (canAsk.value) searchTimer = setTimeout(() => void lookUp(q), SEARCH_PAUSE_MS)
})
function submit() {
  void lookUp(query.value)
}

function chooseCity(city: typeof cities[number]) {
  if (props.busy) return
  selectPoint?.(city.lat, city.lon)
  map?.setView([city.lat, city.lon], Math.min(OFFLINE_PLACE_ZOOM + (tilesOn.value ? 6 : 0), map.getMaxZoom()))
  search.value = ''
  lookUpAddress()
}
function choosePlace(place: Place) {
  if (props.busy) return
  selectPoint?.(place.lat, place.lon)
  map?.setView([place.lat, place.lon], Math.min(tilesOn.value ? STREET_PLACE_ZOOM : OFFLINE_MAX_ZOOM, map.getMaxZoom()))
  search.value = ''
  setAddress(place.detail)
}

// ---------------------------------------------------------------- the pin's address
const address = ref<string | null>(null)
const addressLooking = ref(false)
let addressTimer: ReturnType<typeof setTimeout> | undefined
let addressSeq = 0
function setAddress(text: string | null) {
  clearTimeout(addressTimer)
  addressSeq++
  addressLooking.value = false
  address.value = text
}
/** The pin's address, once it has stayed put for a moment. */
function lookUpAddress() {
  clearTimeout(addressTimer)
  const seq = ++addressSeq
  const conn = hass.conn
  if (!props.online || !conn || !selected.value) return
  addressLooking.value = true
  addressTimer = setTimeout(async () => {
    const [lat, lon] = selected.value ?? [0, 0]
    try {
      const place = await placeAt(conn, lat, lon, locale.value)
      if (seq === addressSeq) address.value = place?.detail ?? t('lp.no_address')
    } catch {
      if (seq === addressSeq) address.value = null
    } finally {
      if (seq === addressSeq) addressLooking.value = false
    }
  }, 900)
}

// ---------------------------------------------------------------- the map
const failed = ref(false)
const ready = ref(false)
/** Street map tiles are showing. */
const tilesOn = ref(false)
const tilesFailed = ref(false)
/** Wheel zoom waits for the map to be clicked or focused; until then this hint shows. */
const wheelHint = ref(false)
const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)
let map: Map | undefined
let marker: Marker | undefined
let disposed = false
let resize: ResizeObserver | undefined
let selectPoint: ((lat: number, lng: number) => void) | undefined
const cleanups: (() => void)[] = []

function listen(el: HTMLElement, type: string, fn: (e: Event) => void, opts?: AddEventListenerOptions) {
  el.addEventListener(type, fn, opts)
  cleanups.push(() => el.removeEventListener(type, fn, opts))
}

/**
 * Zooming with gestures. Pinching (a trackpad's pinch arrives as Ctrl + wheel) and Ctrl/⌘ +
 * wheel always zoom the map. A plain wheel zooms it only once the map is engaged: clicked,
 * touched or focused with the keyboard, until the pointer leaves it or focus moves on. Before
 * that the wheel scrolls the page past the map, and a hint says how to zoom. Touch: two
 * fingers pinch to zoom, one drags. Safari's trackpad pinch comes as gesture events.
 */
function gestures(m: Map, el: HTMLElement, around: HTMLElement) {
  let engaged = false
  let hintTimer: ReturnType<typeof setTimeout> | undefined
  listen(el, 'pointerdown', () => { engaged = true; wheelHint.value = false })
  listen(el, 'pointerleave', (e) => { if ((e as PointerEvent).pointerType === 'mouse') engaged = false })
  listen(el, 'focusin', () => { if (el.matches(':focus-visible') || el.querySelector(':focus-visible')) engaged = true })
  listen(el, 'focusout', (e) => { if (!el.contains((e as FocusEvent).relatedTarget as Node | null)) engaged = false })
  // On the parent, in the capture phase: it decides before Leaflet's own wheel handler sees it.
  listen(around, 'wheel', (e) => {
    const w = e as WheelEvent
    if (w.ctrlKey || w.metaKey || engaged) return
    e.stopPropagation()
    wheelHint.value = true
    clearTimeout(hintTimer)
    hintTimer = setTimeout(() => { wheelHint.value = false }, 1600)
  }, { capture: true })
  cleanups.push(() => clearTimeout(hintTimer))
  let touches = 0
  listen(el, 'touchstart', (e) => { touches = (e as TouchEvent).touches.length }, { passive: true })
  listen(el, 'touchend', (e) => { touches = (e as TouchEvent).touches.length }, { passive: true })
  let startZoom = 0
  listen(el, 'gesturestart', (e) => {
    e.preventDefault()
    startZoom = m.getZoom()
  })
  listen(el, 'gesturechange', (e) => {
    e.preventDefault()
    // Touch pinches are Leaflet's own; this is a trackpad's.
    if (touches) return
    const g = e as Event & { scale: number; clientX: number; clientY: number }
    if (!(g.scale > 0)) return
    m.setZoomAround(m.mouseEventToContainerPoint(g as unknown as MouseEvent), startZoom + Math.log2(g.scale), { animate: false })
  })
}

onMounted(async () => {
  try {
    const L = await import('leaflet')
    if (disposed || !ground.value || !wrap.value) return
    const online = !!props.online
    map = L.map(ground.value, {
      minZoom: 1, maxZoom: online ? STREET_MAX_ZOOM : OFFLINE_MAX_ZOOM,
      zoomSnap: 0.25, zoomDelta: 1,
      // Small, frequent steps: a trackpad pinch follows the fingers, a wheel notch is about one level.
      scrollWheelZoom: true, wheelDebounceTime: 20, wheelPxPerZoomLevel: 60,
      touchZoom: true, bounceAtZoomLimits: false,
      maxBounds: [[-85, -180], [85, 180]], maxBoundsViscosity: 1,
      zoomControl: false,
    }).setView(selected.value ?? [20, 0], selected.value ? (online ? STREET_PLACE_ZOOM - 1 : OFFLINE_PLACE_ZOOM) : 1)
    const m = map
    L.control.zoom({ zoomInTitle: t('lp.zoom_in'), zoomOutTitle: t('lp.zoom_out') }).addTo(m)
    m.attributionControl.setPrefix(false)
    gestures(m, ground.value, wrap.value)
    // The built-in world map: geometry ships in the app bundle and needs no connection.
    const land: GeoLayer = L.geoJSON(countries as unknown as GeoJsonObject, {
      style: { renderer: new L.SVG(), className: 'offline-land', weight: 1, fillOpacity: 1 },
      onEachFeature(feature, layer) {
        const label = document.createElement('span')
        label.textContent = String(feature.properties?.name ?? '')
        layer.bindTooltip(label, { sticky: true })
      },
    }).addTo(m)
    const NATURAL_EARTH = 'Natural Earth · Public domain'
    const OSM = '© <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener noreferrer">OpenStreetMap</a> contributors'
    m.attributionControl.addAttribution(NATURAL_EARTH)

    // Street map tiles, through Runewatt (same origin, as blob: pictures). They take over from
    // the world map once one loads, and give way to it again if they stop coming.
    const session = online ? await hass.freshHttpSession() : null
    if (session && !disposed) {
      let failures = 0
      let inRow = 0
      const fallBack = () => {
        if (tilesFailed.value) return
        tilesFailed.value = true
        tilesOn.value = false
        m.removeLayer(tiles)
        if (!m.hasLayer(land)) land.addTo(m)
        m.attributionControl.removeAttribution(OSM)
        m.attributionControl.addAttribution(NATURAL_EARTH)
        m.setMaxZoom(OFFLINE_MAX_ZOOM)
      }
      const makeTile = (coords: Coords, done: DoneCallback) => {
        const img = document.createElement('img')
        img.alt = ''
        img.setAttribute('role', 'presentation')
        const abort = new AbortController()
        ;(img as HTMLImageElement & { abort?: AbortController }).abort = abort
        // The token is checked for each tile, so a picker left open doesn't send a stale one.
        hass.freshHttpSession().then((now) => fetchTile(now ?? session, coords.z, coords.x, coords.y, abort.signal)).then(
          (url) => {
            img.onload = () => {
              inRow = 0
              if (!tilesOn.value && !tilesFailed.value) {
                tilesOn.value = true
                m.removeLayer(land)
                m.attributionControl.removeAttribution(NATURAL_EARTH)
                m.attributionControl.addAttribution(OSM)
              }
              done(undefined, img)
            }
            img.onerror = () => done(new Error('tile'), img)
            img.src = url
          },
          (e: unknown) => {
            if (abort.signal.aborted) return
            failures++
            inRow++
            if ((!tilesOn.value && failures >= TILE_FAILURES) || inRow >= TILE_FAILURES * 2) fallBack()
            done(e instanceof Error ? e : new Error(String(e)), img)
          },
        )
        return img
      }
      const StreetTiles = class extends L.GridLayer {
        protected override createTile(coords: Coords, done: DoneCallback) {
          return makeTile(coords, done)
        }
      }
      const tiles = new StreetTiles({ tileSize: 256, maxNativeZoom: STREET_MAX_ZOOM, maxZoom: STREET_MAX_ZOOM, updateWhenZooming: false, keepBuffer: 1 })
      tiles.on('tileunload', (e) => {
        const img = (e as unknown as { tile: HTMLImageElement & { abort?: AbortController } }).tile
        img.abort?.abort()
        if (img.src.startsWith('blob:')) URL.revokeObjectURL(img.src)
      })
      tiles.addTo(m)
      cleanups.push(() => tiles.off())
    }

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
          lookUpAddress()
        })
      }
    }
    m.on('click', (e) => {
      if (props.busy) return
      selectPoint?.(e.latlng.lat, e.latlng.lng)
      lookUpAddress()
    })
    if (selected.value) {
      selectPoint(...selected.value)
      lookUpAddress()
    }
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
  if (point) {
    selectPoint?.(point.lat, point.lng)
    lookUpAddress()
  }
}
onBeforeUnmount(() => {
  disposed = true
  clearTimeout(searchTimer)
  clearTimeout(addressTimer)
  searchSeq++
  addressSeq++
  for (const c of cleanups) c()
  resize?.disconnect()
  map?.remove()
})
</script>

<template>
  <div class="picker" data-testid="location-picker">
    <p class="hint">{{ online ? t('lp.pick_hint_online') : t('lp.pick_hint') }}</p>
    <form role="search" @submit.prevent="submit">
      <label class="field">
        <span>{{ online ? t('lp.place_search') : t('lp.city_search') }}</span>
        <input v-model="search" type="search" class="input" :disabled="busy || !ready" autocomplete="off" data-1p-ignore :placeholder="online ? t('lp.place_placeholder') : t('lp.city_placeholder')" enterkeyhint="search" />
      </label>
    </form>
    <div v-if="matches.length || showOnline" class="results">
      <template v-if="matches.length">
        <p v-if="online" class="results-head">{{ t('lp.offline_cities') }}</p>
        <ul class="city-results" data-testid="offline-results">
          <li v-for="city in matches" :key="`${city.name}-${city.lat}-${city.lon}`"><button type="button" :disabled="busy" @click="chooseCity(city)"><strong>{{ city.name }}</strong><span>{{ city.country }}</span></button></li>
        </ul>
      </template>
      <template v-if="showOnline">
        <p class="results-head">{{ t('lp.online_places') }}</p>
        <p v-if="looking" class="hint" role="status">{{ t('lp.searching') }}</p>
        <p v-else-if="lookupFailed" class="hint lookup-failed" role="status">{{ lookupFailed }}</p>
        <ul v-else-if="found?.length" class="city-results place-results" data-testid="online-results">
          <li v-for="place in found" :key="`${place.lat},${place.lon},${place.detail}`"><button type="button" :disabled="busy" @click="choosePlace(place)"><strong>{{ place.name }}</strong><span>{{ place.detail }}</span></button></li>
        </ul>
        <p v-else class="hint" role="status">{{ t('lp.place_no_match') }}</p>
      </template>
    </div>
    <p v-else-if="query.length >= 2 && !canAsk" class="hint" role="status">{{ t('lp.city_no_match') }}</p>
    <div ref="wrap" class="ground-wrap">
      <div ref="ground" class="ground" role="region" :aria-label="t('lp.pick_map')" />
      <p v-if="wheelHint" class="wheel-hint" aria-hidden="true">{{ t('lp.wheel_hint', { key: isMac ? '⌘' : 'Ctrl' }) }}</p>
    </div>
    <p v-if="failed" class="hint" role="status">{{ t('lp.map_failed') }}</p>
    <p v-else-if="tilesFailed" class="hint" role="status">{{ t('lp.tiles_failed') }}</p>
    <output class="coordinates" aria-live="polite">{{ coordinates || t('lp.pick_point') }}</output>
    <p v-if="online && selected && (address || addressLooking)" class="address" data-testid="pin-address" aria-live="polite">{{ addressLooking && !address ? t('lp.address_looking') : address }}</p>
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
.ground-wrap { position: relative; }
.ground { height: clamp(260px, 45vh, 420px); border-radius: var(--radius-m); isolation: isolate; z-index: 0; background: var(--surface-2); }
.wheel-hint { position: absolute; inset: 0; z-index: 1; display: grid; place-items: center; margin: 0; padding: 16px; border-radius: var(--radius-m); background: #000a; color: white; font-weight: 600; text-align: center; pointer-events: none; }
.coordinates { font-variant-numeric: tabular-nums; }
.address { margin: 0; }
.actions { display: flex; flex-wrap: wrap; gap: 8px; }
.ground :deep(.home-pin) { border: 3px solid white; border-radius: 50%; background: var(--accent, #bd5637); box-shadow: 0 2px 8px #0007; }
.ground :deep(.home-pin span) { display: block; width: 6px; height: 6px; margin: 8px; border-radius: 50%; background: white; }
.ground :deep(.leaflet-control-attribution) { font-size: 11px; color: #333; }
</style>

<style scoped>
.ground :deep(.offline-land) { fill: var(--surface-solid); stroke: var(--ink-muted); }
.ground :deep(.leaflet-control-attribution), .ground :deep(.leaflet-bar a), .ground :deep(.leaflet-tooltip) { background: var(--surface-solid); color: var(--ink); border-color: var(--control-line); }
.ground :deep(.leaflet-control-attribution a) { color: inherit; text-decoration: underline; }
.results { display: grid; gap: 6px; }
.results-head { margin: 0; font-size: var(--t-s); font-weight: 600; color: var(--ink-muted); }
.city-results { list-style: none; margin: 0; padding: 4px; border: 1px solid var(--control-line); border-radius: var(--radius-s); background: var(--surface-solid); }
.city-results button { display: flex; gap: 12px; justify-content: space-between; width: 100%; padding: 10px; text-align: left; }
.place-results button { flex-direction: column; gap: 2px; }
.city-results button:hover { background: var(--surface-2); }
.city-results span { color: var(--ink-muted); }
</style>
