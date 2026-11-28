<script setup lang="ts">
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'

const hass = useHass()
</script>

<template>
  <section class="block" aria-labelledby="conn-h">
    <h2 id="conn-h">Connection</h2>
    <dl class="kv">
      <dt>Home</dt>
      <dd>{{ hass.config?.location_name ?? '–' }}</dd>
      <dt>Server</dt>
      <dd>{{ hass.mode === 'demo' ? 'Demo house in this browser' : 'Live server' }}</dd>
      <dt>Version</dt>
      <dd>{{ hass.config?.version ?? '–' }}</dd>
      <dt>Status</dt>
      <dd>{{ hass.status.charAt(0).toUpperCase() + hass.status.slice(1).replace('_', ' ') }}</dd>
    </dl>
    <button class="btn btn-danger" type="button" @click="hass.logout()"><Icon name="logout" :size="18" />Sign out</button>
  </section>
</template>

<style scoped>
.block {
  display: grid;
  gap: 16px;
  max-width: 640px;
}
.block h2 {
  font-size: var(--t-xl);
}
.kv {
  display: grid;
  grid-template-columns: 120px 1fr;
  gap: 8px 16px;
  margin: 0;
}
.kv dt {
  color: var(--ink-muted);
}
.kv dd {
  margin: 0;
}
.block > .btn {
  justify-self: start;
}
</style>
