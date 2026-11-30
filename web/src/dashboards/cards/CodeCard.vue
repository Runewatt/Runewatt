<script setup lang="ts">
import { computed } from 'vue'
import type { Card } from '../types'
import CodeFrame from '@/codecards/CodeFrame.vue'

// A code card on a dashboard (docs/code-cards.md). CodeFrame runs it.
const props = defineProps<{ card: Card }>()
const cardId = computed(() => String(props.card.options?.card ?? ''))
const config = computed(() => props.card.options?.config as Record<string, unknown> | undefined)
</script>

<template>
  <div class="dcard code">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <CodeFrame :card-id="cardId" :config="config" :label="card.title" />
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.code {
  padding: 0;
  gap: 0;
}
.code .dcard-title {
  padding: var(--card-pad, 14px) var(--card-pad, 14px) 0;
}
</style>
