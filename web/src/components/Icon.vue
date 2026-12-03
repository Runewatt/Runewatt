<script setup lang="ts">
import { computed, watchEffect } from 'vue'
import { resolveIcon, loadMdi } from '@/icons/catalog'

const props = withDefaults(defineProps<{ name: string; size?: number | string; label?: string; filled?: boolean }>(), { size: 20 })
const glyph = computed(() => resolveIcon(props.name))
watchEffect(() => { if (props.name.startsWith('mdi:')) void loadMdi().catch(() => {}) })
</script>

<template>
  <svg
    class="icon"
    :width="size"
    :height="size"
    viewBox="0 0 24 24"
    :fill="!glyph.stroke || filled ? 'currentColor' : 'none'"
    :stroke="glyph.stroke ? 'currentColor' : 'none'"
    stroke-width="1.75"
    stroke-linecap="round"
    stroke-linejoin="round"
    :role="label ? 'img' : undefined"
    :aria-label="label"
    :aria-hidden="label ? undefined : 'true'"
    focusable="false"
  >
    <path :d="glyph.path" />
  </svg>
</template>

<style scoped>
.icon {
  flex: none;
  display: block;
}
</style>
