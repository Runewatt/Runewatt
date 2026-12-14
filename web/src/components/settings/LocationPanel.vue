<script setup lang="ts">
import { computed, defineAsyncComponent, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { locale, slotted, t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { useToasts } from '@/stores/toasts'
import { markSeen } from '@/news'
import { browserTimeZone, homeTime, isDefaultHome, locate } from '@/settings/location'
import { formatCoordinates, parseCoordinates } from '@/settings/coordinates'
import { vBusy } from '@/composables/busy'

const store = useServerSettings()
const hass = useHass()
const toasts = useToasts()
const LocationPicker = defineAsyncComponent(() => import('./LocationPicker.vue'))
const picking = ref(false)

const value = (key: string) => store.view?.settings.find((s) => s.key === key)?.value
const home = computed(() => {
  const p = parseCoordinates(String(value('coordinates') ?? ''))
  return p ? { latitude: p[0], longitude: p[1] } : null
})
/** Places and street maps from OpenStreetMap, through the server (Settings › Local network). */
const online = computed(() => value('online_maps') === true && hass.mode === 'live')
const timeZone = computed(() => value('time_zone') as string | undefined)
const unset = computed(() => isDefaultHome(home.value))
const browserTz = browserTimeZone()
const otherTz = computed(() => !!browserTz && browserTz !== timeZone.value)
const sun = computed(() => hass.entities['sun.sun'])
const rise = computed(() => homeTime(sun.value?.attributes.next_rising, timeZone.value, locale.value))
const set = computed(() => homeTime(sun.value?.attributes.next_setting, timeZone.value, locale.value))

const busy = ref<'here' | 'tz' | 'map' | null>(null)
const error = ref<string | null>(null)
const done = ref<string | null>(null)

async function saveMap(coordinates: string) {
  if (busy.value) return
  busy.value = 'map'
  error.value = done.value = null
  try {
    error.value = await store.update({ coordinates })
    if (!error.value) {
      picking.value = false
      done.value = t('lp.saved_map')
      markSeen('home-map-picker')
      markSeen('map-search')
      markSeen('intro-home')
    }
  } finally {
    busy.value = null
  }
}

async function useHere() {
  if (busy.value) return
  markSeen('home-location')
  busy.value = 'here'
  error.value = done.value = null
  try {
    const p = await locate()
    const changes: Record<string, number | string> = { coordinates: formatCoordinates(p.latitude, p.longitude) }
    if (p.elevation != null) changes.elevation = Math.max(-500, Math.min(9000, p.elevation))
    // A new home is usually also on the wrong time zone.
    if (unset.value && otherTz.value && browserTz) changes.time_zone = browserTz
    error.value = await store.update(changes)
    if (!error.value) {
      done.value = t('lp.saved_here')
      picking.value = false
    }
  } catch (e) {
    // Why the browser didn't say where it is: a note that goes away by itself, not a form error.
    toasts.push((e as Error).message, 'error', undefined, 12_000)
  } finally {
    busy.value = null
  }
}

async function useBrowserTz() {
  if (!browserTz || busy.value) return
  busy.value = 'tz'
  error.value = done.value = null
  try {
    error.value = await store.update({ time_zone: browserTz })
    if (!error.value) done.value = t('lp.saved_tz', { tz: browserTz })
  } finally {
    busy.value = null
  }
}
const sunLine = computed(() => slotted(t('lp.sun', { tz: timeZone.value ? t('lp.tz', { tz: timeZone.value }) : '' })))
</script>

<template>
  <section class="card location" aria-labelledby="location-title">
    <h2 id="location-title"><Icon name="sun" :size="18" />{{ t('lp.title') }}<NewPip id="home-location" /></h2>
    <p v-if="unset" class="unset" role="status">{{ t('lp.unset') }}</p>
    <p v-else-if="rise && set" class="sun">
      <template v-for="(part, i) in sunLine" :key="i"
        ><strong v-if="part.slot === 'rise'">{{ rise }}</strong
        ><strong v-else-if="part.slot === 'set'">{{ set }}</strong
        ><template v-else>{{ part.text }}</template></template
      >
    </p>
    <div class="actions">
      <button class="btn" type="button" :disabled="busy !== null" :aria-expanded="picking" data-testid="pick-on-map" @click="picking = !picking">
        <Icon name="map" :size="16" />{{ t('lp.pick_map') }}
      </button>
      <NewPip id="map-search" />
      <button v-busy="busy === 'here'" class="btn" :class="{ 'btn-primary': unset }" type="button" :disabled="busy !== null && busy !== 'here'" data-testid="use-here" @click="useHere">
        <Icon name="home" :size="16" />{{ t('lp.use_here') }}
      </button>
      <button v-if="otherTz" v-busy="busy === 'tz'" class="btn" type="button" :disabled="busy !== null && busy !== 'tz'" data-testid="use-browser-tz" @click="useBrowserTz">
        <Icon name="clock" :size="16" />{{ t('lp.use_tz', { tz: browserTz ?? '' }) }}
      </button>
    </div>
    <p v-if="!picking" class="hint">{{ online ? t('lp.map_source_online') : t('lp.map_source') }}</p>
    <LocationPicker v-if="picking" :home="unset ? null : home" :busy="busy !== null" :saving="busy === 'map'" :online="online" @save="saveMap" @close="picking = false" />
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-else-if="done" class="done" role="status">{{ done }}</p>
    <p class="hint">{{ t('lp.hint') }}</p>
    <p class="hint">{{ t('lp.device_privacy') }}</p>
  </section>
</template>

<style scoped>
.location h2 {
  display: flex;
  align-items: center;
  gap: 8px;
}
.unset {
  padding: 10px 14px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
}
.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin: 12px 0;
}
.actions .btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  max-width: 100%;
  white-space: normal;
  text-align: left;
}
.error {
  color: var(--danger);
}
.done {
  color: var(--ink-muted);
}
.check {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
</style>
