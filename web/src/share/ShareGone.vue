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
        <rect x="9.125" y="5.875" width="3.375" height="20" rx=".75" fill="none" stroke="currentColor" stroke-width="1.6" />
        <path d="M12.375 5.875h4.125l5.25 8.25h-4.375l5.375 12-9.875-10.125h4.375l-4.875-6.75z" class="ember" stroke-width=".5" stroke-linejoin="round" />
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
.ember {
  fill: var(--ink-faint, var(--ink-muted));
}
h1 {
  font-size: var(--t-xl);
}
p {
  color: var(--ink-muted);
}
</style>
