<script setup lang="ts">
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import Icon from './Icon.vue'
import { useHass } from '@/stores/hass'
import { locale, t, type Key } from '@/i18n'

// In place of a page that needs the server, while the app shows the last-known state: Home, the
// dashboards and Entities work from it; the rest waits for the connection.
const hass = useHass()
const route = useRoute()
const home = computed(() => hass.config?.location_name ?? t('cb.your_server'))
// Route titles are English; the ones the menu names are translated, the rest say "This page".
const NAV: Record<string, Key> = {
  Home: 'nav.home',
  Energy: 'nav.energy',
  Entities: 'nav.entities',
  Automations: 'nav.automations',
  Scripts: 'nav.scripts',
  Scenes: 'nav.scenes',
  Plugins: 'nav.plugins',
  Settings: 'nav.settings',
  Dashboards: 'nav.dashboards',
}
const page = computed(() => {
  const title = route.meta.title ? String(route.meta.title) : ''
  const key = NAV[title]
  return key ? t(key) : title && locale.value === 'en' ? title : t('op.this_page')
})
const settings = computed(() => route.path.startsWith('/settings'))
</script>

<template>
  <section class="offline-page" data-testid="offline-page">
    <Icon name="cloud" :size="32" />
    <h1>{{ t('op.title', { page }) }}</h1>
    <p>{{ t('op.body', { home }) }}</p>
    <div class="acts">
      <RouterLink to="/" class="btn btn-primary">{{ t('op.home') }}</RouterLink>
      <!-- A server that moved for good would otherwise leave no way back to the sign-in page. -->
      <button v-if="settings" class="btn btn-ghost" type="button" @click="hass.logout()"><Icon name="logout" :size="18" />{{ t('op.sign_out') }}</button>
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
