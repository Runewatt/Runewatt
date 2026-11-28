<script setup lang="ts">
import { ref } from 'vue'

// Shown when a share link can't be opened: expired, turned off, or the home is unreachable.
defineProps<{ message: string | null }>()
const emit = defineEmits<{ retry: [] }>()
const busy = ref(false)
function retry() {
  busy.value = true
  emit('retry')
}
</script>

<template>
  <main class="gone">
    <div class="card">
      <svg viewBox="0 0 32 32" width="48" height="48" aria-hidden="true">
        <rect x="8.5" y="4.8125" width="2.875" height="22.375" fill="currentColor" />
        <path d="M8.94 8.11 16.24 12.85 9.04 17.04 22.13 27 14.21 17.71 23.76 13.15 11.38 5z" fill="currentColor" stroke="currentColor" stroke-width=".375" stroke-linejoin="round" />
      </svg>
      <h1>This shared dashboard isn’t available</h1>
      <p>{{ message ?? 'This link is incomplete. Ask whoever sent it for a new one.' }}</p>
      <button v-if="message?.startsWith('Couldn’t reach')" class="btn btn-primary" type="button" :disabled="busy" @click="retry">Try again</button>
    </div>
  </main>
</template>

<style scoped>
.gone {
  min-height: 100dvh;
  display: grid;
  place-items: center;
  padding: 24px;
}
.card {
  display: grid;
  gap: 12px;
  justify-items: center;
  text-align: center;
  max-width: 380px;
  color: var(--ink);
}
svg {
  color: var(--ink-muted);
}
h1 {
  font-size: var(--t-xl);
}
p {
  color: var(--ink-muted);
}
</style>
