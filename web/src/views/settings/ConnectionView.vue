<script setup lang="ts">
import Icon from '@/components/Icon.vue'
import { t, type Key } from '@/i18n'
import type { ConnectionStatus } from '@/ha/client'
import { useHass } from '@/stores/hass'

const hass = useHass()
const STATUS: Record<ConnectionStatus, Key> = {
  idle: 'cn.idle',
  connecting: 'status.connecting',
  authenticating: 'cn.authenticating',
  connected: 'status.connected',
  reconnecting: 'status.reconnecting',
  auth_invalid: 'cn.auth_invalid',
  closed: 'cn.closed',
}
</script>

<template>
  <section class="block" aria-labelledby="conn-h">
    <h2 id="conn-h">{{ t('settings.page.connection') }}</h2>
    <dl class="kv">
      <dt>{{ t('nav.home') }}</dt>
      <dd>{{ hass.config?.location_name ?? '–' }}</dd>
      <dt>{{ t('cn.server') }}</dt>
      <dd>{{ hass.mode === 'demo' ? t('cn.demo') : t('cn.live') }}</dd>
      <dt>{{ t(hass.config?.runewatt_version ? 'ab.server_version' : 'ab.ha_version') }}</dt>
      <dd>{{ hass.config?.runewatt_version ?? hass.config?.version ?? '–' }}</dd>
      <dt>{{ t('cn.status') }}</dt>
      <dd>{{ t(STATUS[hass.status]) }}</dd>
    </dl>
    <button class="btn btn-danger" type="button" @click="hass.logout()"><Icon name="logout" :size="18" />{{ t('op.sign_out') }}</button>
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
