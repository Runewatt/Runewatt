<script setup lang="ts">
// The theme's subtitle under a dashboard's headline (themes/text.ts), as plain text.
import { computed, inject } from 'vue'
import { THEME_TEXT } from '@/themes/text'

const text = inject(THEME_TEXT, undefined)
const subtitle = computed(() => text?.value?.subtitle)
</script>

<template>
  <p v-if="subtitle" class="theme-subtitle">{{ subtitle }}</p>
</template>

<style scoped>
.theme-subtitle {
  margin: 2px 0 0;
  font-family: var(--label-font, var(--font-body));
  font-size: var(--t-s);
  letter-spacing: var(--label-tracking, normal);
  color: var(--ink);
}
</style>
