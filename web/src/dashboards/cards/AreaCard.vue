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

// A room at a glance. Entities come from the area registry plus any the card lists. The light
// chip switches the room's lights on or off (lights only, never locks or covers). An area with a
// photo shows it the way the theme says (`photos` in the app theme: behind the text with a shade,
// or a band at the top); the CSS variables come from themes/apply.ts.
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

function toggleLights() {
  const ids = lights.value.map((e) => e.entity_id)
  if (!ids.length) return
  hass.callService('light', lit.value.length ? 'turn_off' : 'turn_on', undefined, { entity_id: ids }).catch(() => {})
}
</script>

<template>
  <div class="dcard area" :class="{ glow: lit.length > 0, photo: withPhoto, bare: !withPhoto }">
    <img v-if="photo" class="area-photo" :src="photo" alt="" />
    <span v-else-if="withPhoto" class="area-photo" aria-hidden="true"></span>
    <span v-else class="area-photo fallback" aria-hidden="true"><Icon :name="area?.icon || 'home'" :size="34" /></span>
    <TapSurface :card="card" class="head-tap">
      <div class="head">
        <span class="dcard-name">{{ name }}</span>
        <span class="reading">
          <template v-if="temp">{{ formatNumber(Number(temp.state), '°') }}°</template>
          <template v-if="temp && hum"> · </template>
          <template v-if="hum">{{ hum.state }}%</template>
          <template v-if="!temp && !hum && climate">{{ climate.attributes.current_temperature }}°</template>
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
/* The photo: fills the card behind the text, or a band at its top, as the theme's variables say. */
.area-photo {
  display: var(--photo-display, block);
  position: var(--photo-position, absolute);
  inset: 0;
  z-index: -1;
  flex: none;
  width: var(--photo-w, 100%);
  height: var(--photo-h, 100%);
  margin: var(--photo-margin, 0);
  border-radius: var(--photo-radius, 0);
  background: var(--surface-2);
  object-fit: cover;
}
/* An area without a photo: the theme can keep the band, tinted or textured, with its icon. */
.area-photo.fallback {
  display: var(--photo-fallback-display, none);
  place-items: center;
  background: var(--photo-fallback-bg, color-mix(in oklab, var(--accent) 14%, var(--surface-2)));
  color: color-mix(in oklab, var(--accent) 70%, var(--ink));
}
.area.photo::after {
  content: '';
  position: absolute;
  inset: 0;
  z-index: -1;
  pointer-events: none;
  background: var(--photo-overlay, linear-gradient(180deg, rgb(0 0 0 / 0.62), rgb(0 0 0 / 0.4) 50%, rgb(0 0 0 / 0.62)));
}
.area.photo {
  color: var(--photo-ink, #fff);
}
.area.photo .reading {
  color: var(--photo-ink-muted, rgb(255 255 255 / 0.86));
}
.area.photo .chip,
.area.photo .lights:not(.on) {
  background: var(--photo-chip, rgb(0 0 0 / 0.4));
}
.area.photo .lights:not(.on) {
  color: inherit;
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
  font-weight: 700;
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
  font-weight: 700;
  font-size: var(--t-s);
  transition: background-color 160ms, color 160ms;
}
.lights.on {
  background: var(--state-light);
  color: #1b1405;
}
</style>
