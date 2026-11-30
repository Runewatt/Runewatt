<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { sentence } from '@/stores/accounts'
import { reportScan } from '@/nfc'

// An NFC tag's page: a tag written in Settings › This device holds this address, so holding a
// phone to it opens it, and it tells the server, which fires tag_scanned for tag triggers.
const hass = useHass()
const route = useRoute()
const router = useRouter()

const id = String(route.params.id ?? '').trim()
// A reload, or the app reopened on this page, mustn't scan it again.
const already = route.query.scanned !== undefined
const state = ref<'waiting' | 'sending' | 'sent' | 'failed'>(already ? 'sent' : 'waiting')
const why = ref('')

async function send() {
  state.value = 'sending'
  try {
    await reportScan(id)
    state.value = 'sent'
    void router.replace({ query: { scanned: '' } })
  } catch (e) {
    state.value = 'failed'
    why.value = sentence(e)
  }
}

onMounted(() => {
  if (!id || already) return
  // Opened by the tag, the app may still be connecting.
  watch(
    () => hass.ready && !!hass.conn,
    (up) => {
      if (up && state.value === 'waiting') void send()
    },
    { immediate: true },
  )
})
</script>

<template>
  <div class="page" data-testid="tag">
    <section class="card">
      <h1><Icon name="qr" :size="22" />Tag <span class="id">{{ id }}</span></h1>
      <p v-if="state === 'waiting' || state === 'sending'" class="hint" data-testid="tag-sending">Telling your home…</p>
      <p v-else-if="state === 'sent'" class="done" data-testid="tag-sent">
        <Icon name="check" :size="18" />Scanned. Automations with this tag as their trigger are running.
      </p>
      <template v-else>
        <p class="error" role="alert" data-testid="tag-failed">{{ why }}</p>
        <button class="btn btn-primary" type="button" data-testid="tag-retry" @click="send"><Icon name="restart" :size="18" />Try again</button>
      </template>
      <div class="acts">
        <RouterLink to="/" class="btn btn-ghost">Go to Home</RouterLink>
        <RouterLink to="/automations/new" class="btn btn-ghost">New automation</RouterLink>
      </div>
    </section>
  </div>
</template>

<style scoped>
.page {
  max-width: 640px;
}
.card {
  display: grid;
  gap: 12px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card > .btn {
  justify-self: start;
}
h1 {
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: var(--t-2xl);
  margin: 0;
}
.id {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: var(--t-m);
  overflow-wrap: anywhere;
}
.hint {
  color: var(--ink-muted);
  margin: 0;
}
.error {
  color: var(--danger);
  margin: 0;
}
.done {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
}
.acts {
  display: flex;
  gap: 10px;
  flex-wrap: wrap;
}
</style>
