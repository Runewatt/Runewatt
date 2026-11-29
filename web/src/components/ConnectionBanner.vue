<script setup lang="ts">
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { atTime } from '@/utils/time'
const hass = useHass()
const home = computed(() => hass.config?.location_name ?? 'your server')
</script>

<template>
  <Transition name="banner">
    <!-- Opened while the server can't be reached: the last-known state, until it's back. -->
    <div v-if="hass.offline" class="banner" role="status" data-testid="offline-banner">
      <span class="spinner" aria-hidden="true"></span>
      <template v-if="hass.stale">Can't reach {{ home }}. Showing what it last showed, {{ atTime(hass.stale) }}. Trying again…</template>
      <template v-else>Can't reach {{ home }}. Trying again…</template>
    </div>
    <div v-else-if="hass.status === 'reconnecting'" class="banner" role="status">
      <span class="spinner" aria-hidden="true"></span>
      Lost the connection to {{ home }}. Reconnecting, controls will catch up when it's back.
    </div>
  </Transition>
</template>

<style scoped>
.banner {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-bottom: 20px;
  padding: 12px 16px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
  color: var(--ink);
  font-size: var(--t-s);
}
.spinner {
  flex: none;
  width: 14px;
  height: 14px;
  border-radius: 50%;
  border: 2px solid var(--warn);
  border-right-color: transparent;
  animation: spin 0.8s linear infinite;
}
@keyframes spin {
  to { transform: rotate(1turn); }
}
.banner-enter-active,
.banner-leave-active {
  transition: opacity 200ms, transform 200ms;
}
.banner-enter-from,
.banner-leave-to {
  opacity: 0;
  transform: translateY(-6px);
}
</style>
