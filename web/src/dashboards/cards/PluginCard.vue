<script setup lang="ts">
import type { Card } from '../types'
import PluginInterface from '@/plugin-ui/PluginInterface.vue'
defineProps<{card:Card}>()
</script>
<template><div class="dcard plugin-card"><PluginInterface :plugin-id="card.options?.plugin_id ?? ''" :page-id="card.options?.page_id ?? ''" :entity-id="card.entity" placement="card" /></div></template>
<style src="./card.css"></style><style scoped>.plugin-card {padding:0;overflow:hidden;}</style>
