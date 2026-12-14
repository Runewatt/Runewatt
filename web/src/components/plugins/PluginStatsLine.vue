<script setup lang="ts">
import { computed } from 'vue'
import { t } from '@/i18n'
import type { PluginStats } from '@/plugins/types'
import { statParts } from '@/plugins/stats'

// Public numbers about a plugin, as the catalog read them that day. Kept muted and apart from the
// trust badge: how popular a plugin is says nothing about whether it's safe to run.
const props = defineProps<{ stats?: PluginStats | null }>()
const parts = computed(() => statParts(props.stats))
</script>

<template>
  <p v-if="parts.length" class="stats-line" :aria-label="t('ps.aria')" data-testid="plugin-stats">
    <span v-for="p in parts" :key="p.key" :class="p.key" :title="p.title">{{ p.text }}</span>
  </p>
</template>

<style scoped>
.stats-line {
  display: flex;
  flex-wrap: wrap;
  gap: 2px 0;
  font-size: var(--t-xs);
  color: var(--ink-muted);
  font-variant-numeric: tabular-nums;
}
.stats-line span + span::before {
  content: '·';
  margin: 0 6px;
  opacity: 0.7;
}
.stats-line .as_of {
  opacity: 0.85;
}
</style>
