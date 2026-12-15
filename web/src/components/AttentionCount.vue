<script setup lang="ts">
// How many things in a part of the app need the owner (plugins waiting to be set up or
// stopped): a number on the navigation, in the warning color so it reads apart from what's
// new. Screen readers get it as words after the place's name.
import { computed } from 'vue'

const props = defineProps<{ count: number; label: string }>()
const shown = computed(() => (props.count > 99 ? '99+' : String(props.count)))
</script>

<template>
  <span v-if="count > 0" class="attn" data-testid="attention-count" :title="label"><span aria-hidden="true">{{ shown }}</span><span class="visually-hidden">{{ label }}</span></span>
</template>

<style scoped>
.attn {
  display: inline-grid;
  place-items: center;
  min-width: 17px;
  height: 17px;
  padding: 0 4px;
  border: 1px solid transparent;
  border-radius: var(--radius-pill);
  background: var(--warn);
  color: color-mix(in oklab, var(--warn) 12%, #000);
  /* Light ink on a dark warning color (light themes), dark ink on a light one (dark themes). */
  color: oklch(from var(--warn) clamp(0, (0.66 - l) * 100, 1) 0 0);
  font-size: 10.5px;
  font-weight: 800;
  line-height: 1;
  font-variant-numeric: tabular-nums;
  box-shadow: 0 0 0 2px var(--bg);
}
</style>
