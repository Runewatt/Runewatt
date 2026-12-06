<script setup lang="ts">
import { useRoute } from 'vue-router'
import PluginInterface from '@/plugin-ui/PluginInterface.vue'
const route = useRoute()
</script>
<template><div class="plugin-page"><PluginInterface :plugin-id="String(route.params.plugin)" :page-id="String(route.params.page)" :entity-id="typeof route.query.entity === 'string' ? route.query.entity : null" /></div></template>
<style scoped>.plugin-page { display:flex; height:calc(100dvh - 32px); min-height:320px; }@media(max-width:760px){.plugin-page {height:calc(100dvh - 88px);}}</style>
