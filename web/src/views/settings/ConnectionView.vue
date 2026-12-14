<script setup lang="ts">
import Icon from '@/components/Icon.vue'
import { t, type Key } from '@/i18n'
import type { ConnectionStatus } from '@/ha/client'
import { useHass } from '@/stores/hass'
import { useBusy, vBusy } from '@/composables/busy'

const hass = useHass()
const busy = useBusy()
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
  <section class="block">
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
    <button v-busy="busy.is()" class="btn btn-danger" type="button" @click="busy.run(hass.logout)"><Icon name="logout" :size="18" />{{ t('op.sign_out') }}</button>
  </section>
</template>

<style scoped>
.block {
  display: grid;
  gap: 16px;
  max-width: 640px;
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
