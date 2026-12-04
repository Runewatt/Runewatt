<script setup lang="ts">
import { onMounted } from 'vue'
import { useServerSettings } from '@/stores/settings'
const settings = useServerSettings()
onMounted(() => { if (!settings.view) void settings.refresh() })
</script>
<template>
  <button v-if="settings.pending.length || settings.applying" class="btn btn-primary btn-small" type="button" :disabled="settings.applying" @click="settings.apply()">
    {{ settings.applying ? 'Applying…' : `Apply (${settings.pending.length})` }}
  </button>
</template>
