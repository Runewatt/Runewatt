<script setup lang="ts">
import { t } from '@/i18n'
defineProps<{ version: string }>()
</script>

<template>
  <span class="plugin-version" :title="`${t('cn.version')} ${version}`">v{{ version }}</span>
</template>

<style scoped>
.plugin-version {
  display: inline-flex;
  flex: none;
  align-items: center;
  padding: 2px 7px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  color: var(--ink-muted);
  font-size: var(--t-xs);
  font-weight: 500;
  line-height: 1.4;
  white-space: nowrap;
}
</style>
