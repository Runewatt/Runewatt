<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import { deviceIdentity } from '@/plugins/deviceIdentity'
import type { NetworkHost } from '@/plugins/types'
import { useNetworkIcons } from '@/stores/networkIcons'

const props = defineProps<{ host: NetworkHost }>()
const icons = useNetworkIcons()
const identity = computed(() => deviceIdentity(props.host))
</script>

<template>
  <span class="device-icon" aria-hidden="true">
    <Icon :name="icons.icon(host)" :size="24" />
    <span v-if="identity.brandIcon && !icons.selected(host)" class="brand"><Icon :name="identity.brandIcon" :size="12" /></span>
    <span v-else-if="identity.brandMark && !icons.selected(host)" class="brand brand-text">{{ identity.brandMark }}</span>
  </span>
</template>

<style scoped>
.device-icon { position: relative; display: grid; place-items: center; width: 40px; height: 40px; flex: none; border-radius: 12px; color: var(--accent); background: color-mix(in srgb, var(--accent) 14%, transparent); }
.brand { position: absolute; right: -3px; bottom: -3px; display: grid; place-items: center; width: 19px; height: 19px; border-radius: 6px; border: 1px solid var(--line); background: var(--surface); color: var(--ink); }
.brand-text { width: 23px; font-size: 9px; font-weight: 800; }
</style>
