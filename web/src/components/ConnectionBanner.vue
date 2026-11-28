<script setup lang="ts">
import { useHass } from '@/stores/hass'
const hass = useHass()
</script>

<template>
  <Transition name="banner">
    <div v-if="hass.status === 'reconnecting'" class="banner" role="status">
      <span class="spinner" aria-hidden="true"></span>
      Lost the connection to {{ hass.config?.location_name ?? 'your server' }}. Reconnecting, controls will catch up when it's back.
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
