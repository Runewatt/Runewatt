<script setup lang="ts">
import { computed } from 'vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { renderTemplate } from '../model'

const props = defineProps<{ card: Card }>()
const hass = useHass()
// Plain text only: interpolated with {{ }} below, never v-html.
const text = computed(() => renderTemplate(props.card.options?.template ?? '', hass.entities))
const size = computed(() => props.card.options?.size ?? 'm')
</script>

<template>
  <div class="dcard vtext" :class="`size-${size}`">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <p class="words" aria-live="polite">{{ text }}</p>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.vtext {
  justify-content: flex-end;
}
.words {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  letter-spacing: calc(var(--tracking, 0em) - 0.01em);
  line-height: 1.12;
  text-wrap: pretty;
  max-width: 34ch;
}
.size-s .words {
  font-size: var(--t-l);
}
.size-m .words {
  font-size: var(--t-2xl);
}
.size-l .words {
  font-size: var(--t-3xl);
  line-height: 1.02;
}
</style>
