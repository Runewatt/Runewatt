<script setup lang="ts">
import { computed, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { useNow } from '@/composables/useNow'
import { moodTiles, type MoodTile } from '../homeCards'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'

// A tile per home mode (a select's options) or per scene and script; the one in use is marked.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const now = useNow(60_000)
const tiles = computed(() => moodTiles(props.card, hass.entities, now.value))
const busy = ref<string | null>(null)
const missing = computed(() => (props.card.entity ? !hass.entities[props.card.entity] : !tiles.value.length))

async function choose(tile: MoodTile) {
  if (busy.value) return
  const [domain, service] = tile.service.split('.') as [string, string]
  busy.value = tile.key
  try {
    await hass.callService(domain, service, tile.data, { entity_id: tile.entity })
  } catch {
    /* the store shows a toast */
  } finally {
    busy.value = null
  }
}
</script>

<template>
  <div class="dcard mood" role="group" :aria-label="card.title || t('ct.mood')">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <div v-if="!missing" class="grid">
      <button v-for="tile in tiles" :key="tile.key" type="button" class="mtile" :class="{ on: tile.active }" v-busy="busy === tile.key" :aria-pressed="tile.active" @click="choose(tile)">
        <span class="sym"><Icon :name="tile.icon" :size="22" /></span>
        <span class="label">{{ tile.label }}</span>
        <span v-if="tile.active" class="dot" aria-hidden="true"></span>
      </button>
    </div>
    <p v-else class="dcard-missing">{{ t('mood.none') }}</p>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
/* The card itself is only a frame: each tile is drawn as a card of the theme's. */
.mood {
  min-height: 0;
  padding: 0;
  background: none;
  border: 0;
  box-shadow: none;
  backdrop-filter: none;
  -webkit-backdrop-filter: none;
  overflow: visible;
}
.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 150px), 1fr));
  gap: var(--dash-gap, 14px);
}
.mtile {
  position: relative;
  display: flex;
  align-items: center;
  gap: 14px;
  min-height: 84px;
  padding: 14px 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  color: var(--ink);
  border: var(--card-outline, var(--outline));
  box-shadow: var(--card-elev, var(--elev-1));
  text-align: start;
  transition: transform 160ms var(--ease-spring), background-color 160ms, border-color 160ms;
}
.mtile:hover {
  background: color-mix(in oklab, var(--accent) 6%, var(--surface));
}
.mtile:active {
  transform: scale(0.98);
}
.sym {
  display: grid;
  place-items: center;
  flex: none;
  width: 44px;
  height: 44px;
  border-radius: var(--radius-s);
  background: color-mix(in oklab, var(--accent) 10%, var(--surface));
  color: var(--ink-muted);
}
.label {
  min-width: 0;
  font-family: var(--font-display);
  font-weight: var(--weight-strong);
  font-size: var(--t-m);
  line-height: 1.2;
}
.mtile.on {
  background: color-mix(in oklab, var(--on) 14%, var(--surface));
  border-color: color-mix(in oklab, var(--on) 30%, transparent);
}
.mtile.on .sym {
  background: color-mix(in oklab, var(--on) 20%, var(--surface));
  color: color-mix(in oklab, var(--on) 70%, var(--ink));
}
.dot {
  position: absolute;
  top: 12px;
  inset-inline-end: 14px;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--on);
}
</style>
