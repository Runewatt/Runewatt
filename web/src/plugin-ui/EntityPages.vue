<script setup lang="ts">
import { ref, watch } from 'vue'
import { useHass } from '@/stores/hass'
import { readerLanguage } from '@/i18n'
import { pageLocation, type PluginPage } from './types'
const props = defineProps<{ entityId: string }>()
const emit = defineEmits<{open:[]}>()
const hass = useHass(), pages = ref<PluginPage[]>([])
let epoch = 0
watch(() => [props.entityId,hass.conn,readerLanguage.value], async () => {
  const n = ++epoch; pages.value = []
  if (!hass.conn || hass.mode === 'share') return
  try { const all = await hass.conn.sendMessagePromise<PluginPage[]>({type:'runewatt/plugin_ui/list',language:readerLanguage.value}); if(n===epoch) pages.value = all.filter(p => p.entity_id === props.entityId && p.placements.includes('entity')) } catch { /* Older hosts have no plugin interfaces. */ }
}, {immediate:true})
</script>
<template><div v-if="pages.length" class="entity-pages"><RouterLink v-for="p in pages" :key="p.id" class="btn" :to="pageLocation(p)" @click="emit('open')">{{ p.title }}</RouterLink></div></template>
<style scoped>.entity-pages { display:flex; flex-wrap:wrap; gap:8px; }</style>
