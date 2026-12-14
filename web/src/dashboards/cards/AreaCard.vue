<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { domainOf, formatNumber, stateWord } from '@/utils/entity'
import { t } from '@/i18n'
import TapSurface from '../TapSurface.vue'
import { areaPhotoUrl, hasPhoto } from '@/ha/areaPhotos'
import { vBusy } from '@/composables/busy'

// A room at a glance. Entities come from the area registry plus any the card lists. The light
// chip switches the room's lights on or off (lights only, never locks or covers). An area with a
// photo shows it the way the theme says (`photos` in the app theme: behind the text under a
// shade, or a band at the top, maybe with the temperature as a badge on it); the CSS variables
// come from themes/apply.ts (photoVars).
const props = defineProps<{ card: Card }>()
const hass = useHass()
const areaId = computed(() => props.card.options?.area ?? '')
const area = computed(() => hass.areas.find((a) => a.area_id === areaId.value))
const members = computed<HassEntity[]>(() => {
  const ids = new Set((hass.areaGroups.groups.get(areaId.value) ?? []).map((e) => e.entity_id))
  for (const id of props.card.entities ?? []) ids.add(id)
  return [...ids].map((id) => hass.entities[id]).filter((e): e is HassEntity => !!e)
})
const byClass = (dc: string) => members.value.find((e) => domainOf(e.entity_id) === 'sensor' && e.attributes.device_class === dc)
const temp = computed(() => byClass('temperature'))
const hum = computed(() => byClass('humidity'))
const lights = computed(() => members.value.filter((e) => domainOf(e.entity_id) === 'light'))
const lit = computed(() => lights.value.filter((e) => e.state === 'on'))
const alerts = computed(() =>
  members.value.filter((e) => domainOf(e.entity_id) === 'binary_sensor' && e.state === 'on').map((e) => ({ id: e.entity_id, dc: String(e.attributes.device_class ?? '') })),
)
const climate = computed(() => members.value.find((e) => domainOf(e.entity_id) === 'climate'))
const media = computed(() => members.value.find((e) => domainOf(e.entity_id) === 'media_player' && e.state === 'playing'))
const withPhoto = computed(() => hasPhoto(area.value))
const photo = computed(() => areaPhotoUrl(area.value))
const name = computed(() => props.card.title || area.value?.name || areaId.value.replace(/_/g, ' '))
const degrees = computed(() => {
  if (temp.value) return `${formatNumber(Number(temp.value.state), '°')}°`
  const current = climate.value?.attributes.current_temperature
  return current !== undefined && current !== null ? `${current}°` : ''
})
// Devices in the area: entities sharing a device count once, and one without a device counts alone.
const deviceCount = computed(() => {
  const deviceOf = new Map(hass.registry.map((r) => [r.entity_id, r.device_id]))
  return new Set(members.value.map((e) => deviceOf.get(e.entity_id) ?? e.entity_id)).size
})

// Until the server answers for the room's lights, the chip shows it and a second press does nothing.
const switching = computed(() => lights.value.some((e) => hass.pending(e.entity_id)))
function toggleLights() {
  const ids = lights.value.map((e) => e.entity_id)
  if (!ids.length || switching.value) return
  hass.callService('light', lit.value.length ? 'turn_off' : 'turn_on', undefined, { entity_id: ids }).catch(() => {})
}
</script>

<template>
  <div class="dcard area" :class="{ glow: lit.length > 0, photo: withPhoto, bare: !withPhoto }">
    <img v-if="photo" class="area-photo" :src="photo" alt="" />
    <span v-else-if="withPhoto" class="area-photo" aria-hidden="true"></span>
    <span v-else class="area-photo fallback" aria-hidden="true"><Icon :name="area?.icon || 'home'" :size="34" /></span>
    <span v-if="degrees" class="badge"><Icon name="thermometer" :size="13" />{{ degrees }}</span>
    <TapSurface :card="card" class="head-tap">
      <div class="head">
        <span class="dcard-name">{{ name }}</span>
        <span class="reading">
          <span class="line-reading">
            <template v-if="temp">{{ formatNumber(Number(temp.state), '°') }}°</template>
            <template v-if="temp && hum"> · </template>
            <template v-if="hum">{{ hum.state }}%</template>
            <template v-if="!temp && !hum && climate">{{ climate.attributes.current_temperature }}°</template>
          </span>
          <span v-if="members.length" class="line-devices">{{ t('ra.n_devices', { count: deviceCount }) }}<template v-if="hum"> · {{ hum.state }}%</template></span>
        </span>
      </div>
    </TapSurface>
    <div class="row">
      <span v-if="climate" class="chip" :class="{ heat: climate.attributes.hvac_action === 'heating', cool: climate.attributes.hvac_action === 'cooling' }">
        <Icon :name="climate.attributes.hvac_action === 'cooling' ? 'snow' : 'flame'" :size="15" />
        {{ climate.attributes.temperature }}°
      </span>
      <span v-if="media" class="chip"><Icon name="speaker" :size="15" /> {{ stateWord('playing') }}</span>
      <span v-for="a in alerts" :key="a.id" class="chip alert">
        <Icon :name="a.dc === 'motion' || a.dc === 'occupancy' ? 'motion' : a.dc === 'window' ? 'window' : 'door'" :size="15" />
        {{ a.dc === 'motion' || a.dc === 'occupancy' ? t('ra.motion') : stateWord('open') }}
      </span>
      <span class="grow"></span>
      <button
        v-if="lights.length"
        class="lights"
        :class="{ on: lit.length > 0 }"
        type="button"
        :aria-pressed="lit.length > 0"
        v-busy="switching"
        :aria-label="lit.length ? t('ra.turn_off', { count: lit.length, name }) : t('ra.turn_on', { name })"
        @click="toggleLights"
      >
        <Icon name="bulb" :size="18" />
        <span>{{ lit.length ? t('ra.n_on', { count: lit.length }) : stateWord('off') }}</span>
      </button>
    </div>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.area {
  justify-content: space-between;
  background:
    radial-gradient(120% 90% at 100% 0%, color-mix(in oklab, var(--accent) 16%, transparent), transparent 60%),
    var(--surface);
}
.area.glow {
  background:
    radial-gradient(120% 90% at 100% 0%, color-mix(in oklab, var(--state-light, var(--accent)) 26%, transparent), transparent 62%),
    var(--surface);
}
/*
 * The photo, as the theme's variables say (themes/apply.ts, photoVars): behind the text under a
 * shade (--photo-cover 1), or a band at the top (0), edge to edge or inset (--photo-inset) and
 * arched (--photo-arch). The variables are plain values; padding, corners and colors come from
 * this card's own scope, so a dashboard theme's cards frame the photo right too.
 */
.area {
  --bleed: calc((1 - var(--photo-cover, 1)) * (1 - var(--photo-inset, 0)));
  --round-s: calc((var(--photo-inset, 0) - var(--photo-arch, 0)) * var(--radius-s));
}
.area-photo {
  display: var(--photo-display, block);
  position: var(--photo-position, absolute);
  inset: 0;
  z-index: -1;
  flex: none;
  width: calc(100% + 2 * var(--card-pad, 14px) * var(--bleed));
  height: var(--photo-h, 100%);
  margin: calc(-1 * var(--card-pad, 14px) * var(--bleed)) calc(-1 * var(--card-pad, 14px) * var(--bleed)) 0;
  border-radius: calc(var(--photo-arch, 0) * 50% + var(--round-s)) calc(var(--photo-arch, 0) * 50% + var(--round-s))
    calc(var(--photo-inset, 0) * var(--radius-s)) calc(var(--photo-inset, 0) * var(--radius-s)) /
    calc(var(--photo-arch, 0) * 42% + var(--round-s)) calc(var(--photo-arch, 0) * 42% + var(--round-s))
    calc(var(--photo-inset, 0) * var(--radius-s)) calc(var(--photo-inset, 0) * var(--radius-s));
  background: var(--surface-2);
  object-fit: cover;
}
/* An area without a photo: a band can keep its place, tinted or textured, with the area's icon. */
.area-photo.fallback {
  display: var(--photo-fallback-display, none);
  place-items: center;
  background-color: color-mix(in oklab, var(--accent) calc(var(--photo-fallback-tint, 1) * 14%), var(--surface-2));
  background-image: var(--photo-fallback-image, none);
  background-size: var(--page-texture-size, 256px);
  background-position: var(--page-texture-position, 0 0);
  color: color-mix(in oklab, var(--accent) 70%, var(--ink));
}
/* Over a photo behind the text: a shade (or the accent's tint) the theme keeps dark enough. */
.area.photo::after {
  content: '';
  position: absolute;
  inset: 0;
  z-index: -1;
  pointer-events: none;
  background: var(--photo-overlay-color, #000);
  opacity: calc(var(--photo-shade, 0.62) * var(--photo-cover, 1));
}
.area.photo {
  color: color-mix(in srgb, var(--photo-ink, #fff) calc(var(--photo-cover, 1) * 100%), var(--ink));
}
.area.photo .reading {
  color: color-mix(in srgb, var(--photo-ink, #fff) calc(var(--photo-cover, 1) * 100%), var(--ink-muted));
}
.area.photo .chip,
.area.photo .lights:not(.on) {
  background: color-mix(in srgb, color-mix(in srgb, var(--photo-overlay-color, #000) 45%, transparent) calc(var(--photo-cover, 1) * 100%), var(--surface-2));
}
.area.photo .lights:not(.on) {
  color: color-mix(in srgb, var(--photo-ink, #fff) calc(var(--photo-cover, 1) * 100%), var(--ink-muted));
}
/*
 * The temperature as a badge on the band (`photos.reading: badge`), on frosted glass; the line under
 * the name then counts devices. Cards whose band shows no photo follow the -bare variables.
 */
.badge {
  display: none;
  position: absolute;
  z-index: 1;
  top: calc(10px + var(--card-pad, 14px) * var(--photo-inset, 0));
  left: calc(10px + var(--card-pad, 14px) * var(--photo-inset, 0));
  align-items: center;
  gap: 3px;
  height: 24px;
  padding: 0 8px;
  border-radius: var(--radius-pill);
  background: color-mix(in srgb, var(--surface-solid, var(--surface)) 78%, transparent);
  backdrop-filter: blur(6px);
  color: var(--ink);
  font-size: var(--t-xs);
  font-variant-numeric: tabular-nums;
}
.area.photo .badge {
  display: var(--photo-badge, none);
}
.area.bare .badge {
  display: var(--photo-badge-bare, none);
}
.line-devices {
  display: none;
}
.area.photo .line-reading {
  display: var(--photo-line, inline);
}
.area.photo .line-devices {
  display: var(--photo-badge, none);
}
.area.bare .line-reading {
  display: var(--photo-line-bare, inline);
}
.area.bare .line-devices {
  display: var(--photo-badge-bare, none);
}
.head-tap {
  margin: -6px;
  padding: 6px;
}
.head {
  display: grid;
  gap: 2px;
}
.head .dcard-name {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: var(--t-l);
}
.reading {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
.row {
  /* Kept at the bottom, so the name sits right under a band whether or not a reading follows it. */
  margin-top: auto;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}
.grow {
  flex: 1;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 28px;
  padding: 0 10px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
}
.chip.heat {
  color: var(--state-heat);
}
.chip.cool {
  color: var(--state-cool);
}
.chip.alert {
  color: var(--state-alarm, var(--danger));
}
.lights {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 40px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  transition: background-color 160ms, color 160ms;
}
.lights.on {
  background: var(--lit);
  color: var(--lit-ink);
}
</style>
