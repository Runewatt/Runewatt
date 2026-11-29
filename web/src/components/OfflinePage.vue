<script setup lang="ts">
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import Icon from './Icon.vue'
import { useHass } from '@/stores/hass'

// In place of a page that needs the server, while the app shows the last-known state: Home, the
// dashboards and Entities work from it; the rest waits for the connection.
const hass = useHass()
const route = useRoute()
const home = computed(() => hass.config?.location_name ?? 'your server')
const settings = computed(() => route.path.startsWith('/settings'))
</script>

<template>
  <section class="offline-page" data-testid="offline-page">
    <Icon name="cloud" :size="32" />
    <h1>{{ String(route.meta.title ?? 'This page') }} needs the connection</h1>
    <p>It opens when Runewatt can reach {{ home }} again. Meanwhile, Home, your dashboards and Entities show what it last showed.</p>
    <div class="acts">
      <RouterLink to="/" class="btn btn-primary">Go to Home</RouterLink>
      <!-- A server that moved for good would otherwise leave no way back to the sign-in page. -->
      <button v-if="settings" class="btn btn-ghost" type="button" @click="hass.logout()"><Icon name="logout" :size="18" />Sign out</button>
    </div>
  </section>
</template>

<style scoped>
.offline-page {
  display: grid;
  justify-items: start;
  gap: 10px;
  max-width: 460px;
  padding: 32px 0;
  color: var(--ink-muted);
}
.offline-page h1 {
  color: var(--ink);
  font-size: var(--t-xl);
}
.acts {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 6px;
}
</style>
