<script setup lang="ts">
import { computed } from 'vue'
import { RouterLink } from 'vue-router'
import { deviceName } from '@/ha/registry'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import Icon from '@/components/Icon.vue'
const hass = useHass()
const devices = computed(() => {
  const counts = new Map<string, number>()
  for (const entity of hass.registry) if (entity.device_id && !entity.disabled_by)
    counts.set(entity.device_id, (counts.get(entity.device_id) ?? 0) + 1)
  return hass.devices.map((d) => ({ ...d, label: deviceName(d), count: counts.get(d.id) ?? 0 }))
    .sort((a, b) => a.label.localeCompare(b.label))
})
</script>
<template>
  <section class="devices" aria-labelledby="home-devices-title">
    <h2 id="home-devices-title">{{ t(devices.length ? 'db.your_devices' : hass.entityList.length ? 'db.no_controls_title' : 'db.no_devices_title') }}</h2>
    <p>{{ t(devices.length ? 'db.device_details' : hass.entityList.length ? 'db.no_controls' : 'db.no_devices') }}</p>
    <ul v-if="devices.length">
      <li v-for="device in devices" :key="device.id">
        <RouterLink :to="{ path: '/entities', query: { device: device.id } }">
          <Icon name="package" :size="22" />
          <span><strong>{{ device.label }}</strong><small>{{ [device.manufacturer, device.model].filter(Boolean).join(' · ') }}</small></span>
          <small>{{ t('ent.sub', { count: device.count }) }}</small><Icon name="chevron" :size="16" />
        </RouterLink>
      </li>
    </ul>
    <RouterLink v-if="devices.length || hass.entityList.length" to="/entities" class="link">{{ t('ent.show_all') }}</RouterLink>
    <RouterLink v-else to="/plugins" class="btn btn-primary">{{ t('db.browse') }}</RouterLink>
  </section>
</template>
<style scoped>
.devices { width: 100%; text-align: left; }
.devices > p { color: var(--ink-muted); }
ul { list-style: none; padding: 0; display: grid; gap: 8px; }
a:not(.link) { display: flex; align-items: center; gap: 12px; padding: 16px; background: var(--surface); border-radius: var(--radius-m); color: var(--ink); text-decoration: none; }
a:hover { background: var(--surface-2); }
a > span { flex: 1; min-width: 0; }
strong, small { display: block; overflow-wrap: anywhere; }
small { color: var(--ink-muted); }
a > svg { flex-shrink: 0; }
</style>
