<script setup lang="ts">
import { useRoute } from 'vue-router'
import PluginInterface from '@/plugin-ui/PluginInterface.vue'
const route = useRoute()
</script>
<template><div class="plugin-page"><PluginInterface :plugin-id="String(route.params.plugin)" :page-id="String(route.params.page)" :entity-id="typeof route.query.entity === 'string' ? route.query.entity : null" /></div></template>
<style scoped>
.plugin-page { display: flex; flex: 1 1 0; min-width: 0; min-height: 0; overflow: hidden; }
</style>
