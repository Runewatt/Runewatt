<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { sentence } from '@/stores/accounts'
import { reportScan } from '@/nfc'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'

// An NFC tag's page: a tag written in Settings › This device holds this address, so holding a
// phone to it opens it. A tap on Run tells the server, which fires tag_scanned for tag triggers.
// It never runs on its own: the address is a link too, and anyone who has read the tag could
// send it (v0.4 review). Scanning from Settings › This device runs it at once.
const hass = useHass()
const route = useRoute()
const router = useRouter()

const id = String(route.params.id ?? '').trim()
// A reload, or the app reopened on this page, mustn't scan it again.
const already = route.query.scanned !== undefined
const state = ref<'ready' | 'sending' | 'sent' | 'failed'>(already ? 'sent' : 'ready')
const why = ref('')
// Opened by the tag, the app may still be connecting.
const up = computed(() => hass.ready && !!hass.conn)

async function send() {
  if (state.value === 'sending') return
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
</script>

<template>
  <div class="page" data-testid="tag">
    <section class="card">
      <h1><Icon name="qr" :size="22" />{{ t('tag.label') }} <span class="id">{{ id }}</span></h1>
      <template v-if="state === 'ready' || state === 'sending'">
        <p class="hint">{{ t('tag.ask') }}</p>
        <button v-busy="state === 'sending'" class="btn btn-primary run" type="button" data-testid="tag-run" :disabled="!id || !up" @click="send">
          <Icon name="play" :size="18" />{{ up ? t('tag.run') : t('lg.connecting') }}
        </button>
      </template>
      <p v-else-if="state === 'sent'" class="done" data-testid="tag-sent">
        <Icon name="check" :size="18" />{{ t('tag.sent') }}
      </p>
      <template v-else>
        <p class="error" role="alert" data-testid="tag-failed">{{ why }}</p>
        <button class="btn btn-primary" type="button" data-testid="tag-retry" @click="send"><Icon name="restart" :size="18" />{{ t('gen.try_again') }}</button>
      </template>
      <div class="acts">
        <RouterLink to="/" class="btn btn-ghost">{{ t('op.home') }}</RouterLink>
        <RouterLink to="/automations/new" class="btn btn-ghost">{{ t('au.new') }}</RouterLink>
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
.run,
.send {
  justify-self: start;
}
.acts {
  display: flex;
  gap: 10px;
  flex-wrap: wrap;
}
</style>
