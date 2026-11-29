<script setup lang="ts">
import { computed, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { isDefaultHome } from '@/settings/location'
import { loadJSON, saveJSON } from '@/utils/storage'

// A new server's home is in Amsterdam until someone sets it, so its sunrise, sunset and home zone
// are wrong. Say so once, where everyone signed in will see it, until it's set or dismissed.
const KEY = 'runewatt.location-nudge-dismissed'
const hass = useHass()
const dismissed = ref(loadJSON<boolean>(KEY, false))
const show = computed(() => hass.mode === 'live' && !hass.offline && !dismissed.value && isDefaultHome(hass.config))

function dismiss() {
  dismissed.value = true
  saveJSON(KEY, true)
}
</script>

<template>
  <div v-if="show" class="nudge" role="status" data-testid="location-nudge">
    <Icon name="sun" :size="18" />
    <span>Sunrise, sunset and the home zone are set for Amsterdam. Tell Runewatt where your home is so they happen at the right time.</span>
    <RouterLink class="btn btn-primary" to="/settings/home">Set location</RouterLink>
    <button class="icon-btn" type="button" aria-label="Not now" @click="dismiss"><Icon name="close" :size="16" /></button>
  </div>
</template>

<style scoped>
.nudge {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px;
  margin-bottom: 20px;
  padding: 12px 16px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
  color: var(--ink);
  font-size: var(--t-s);
}
.nudge span {
  flex: 1 1 260px;
}
.icon-btn {
  background: none;
  border: 0;
  color: var(--ink-muted);
  cursor: pointer;
  padding: 4px;
}
</style>
