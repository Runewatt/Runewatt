<script setup lang="ts">
import { onMounted } from 'vue'
import { useServerSettings } from '@/stores/settings'
import { vBusy } from '@/composables/busy'
const settings = useServerSettings()
onMounted(() => { if (!settings.view) void settings.refresh() })
</script>
<template>
  <button v-if="settings.pending.length || settings.applying" v-busy="settings.applying" class="btn btn-primary btn-small" type="button" @click="settings.apply()">
    {{ `Apply (${settings.pending.length})` }}
  </button>
</template>
