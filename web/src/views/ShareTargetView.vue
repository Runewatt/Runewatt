<script setup lang="ts">
import { computed, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { useNotifications } from '@/stores/notifications'
import { sentence } from '@/stores/accounts'
import { SHARE_DOCS } from '@/utils/docs'

// Something shared to the installed app from another app's share sheet (the manifest's
// share_target sends it here as ?subject=&text=&url=). The server fires Home Assistant's
// mobile_app.share with it, so automations written for the phone apps act on it as they are.
// Only on a tap: a link to this page can carry anything, from anyone (v0.4 review).
const hass = useHass()
const notes = useNotifications()
const route = useRoute()
const router = useRouter()

const one = (v: unknown) => String((Array.isArray(v) ? v[0] : v) ?? '').trim()
const shared = { subject: one(route.query.subject), text: one(route.query.text), url: one(route.query.url) }
const nothing = !shared.text && !shared.url

const state = ref<'ready' | 'sending' | 'sent' | 'failed'>('ready')
const why = ref('')
// Opened from the share sheet, the app may still be connecting.
const up = computed(() => hass.ready && !!hass.conn)

async function send() {
  state.value = 'sending'
  try {
    // Say which of your devices it came from, when this one gets notifications.
    await notes.refresh().catch(() => {})
    const device = notes.thisDevice?.id
    await hass.conn!.sendMessagePromise({ type: 'runewatt/share', ...shared, ...(device ? { device_id: device } : {}) } as never)
    state.value = 'sent'
    // Reloading the page mustn't share it again.
    void router.replace({ query: {} })
  } catch (e) {
    state.value = 'failed'
    why.value = /unknown.command/i.test(String((e as Error)?.message ?? e))
      ? 'This server doesn’t take shares. Sharing needs Runewatt’s own server.'
      : sentence(e)
  }
}
</script>

<template>
  <div class="page" data-testid="share-target">
    <header class="head">
      <h1>Shared with your home</h1>
      <p class="sub">Automations that listen for <code>mobile_app.share</code> get what you share to Runewatt from other apps, as from Home Assistant's phone apps.</p>
    </header>

    <section class="card">
      <p v-if="nothing" class="hint" data-testid="share-nothing">Nothing came with the share. Share a page or some text to Runewatt from another app's share menu.</p>
      <template v-else>
        <dl class="what">
          <template v-if="shared.subject"><dt>Title</dt><dd>{{ shared.subject }}</dd></template>
          <template v-if="shared.url"><dt>Link</dt><dd class="wrap">{{ shared.url }}</dd></template>
          <template v-if="shared.text"><dt>Text</dt><dd class="wrap">{{ shared.text }}</dd></template>
        </dl>
        <button v-if="state === 'ready' || state === 'sending'" class="btn btn-primary send" type="button" data-testid="share-send" :disabled="!up || state === 'sending'" @click="send">
          <Icon name="share" :size="18" />{{ state === 'sending' ? 'Sending…' : up ? 'Share with your home' : 'Connecting…' }}
        </button>
        <p v-else-if="state === 'sent'" class="done" data-testid="share-sent"><Icon name="check" :size="18" />Sent. Automations listening for it have it now.</p>
        <template v-else>
          <p class="error" role="alert" data-testid="share-failed">{{ why }}</p>
          <button class="btn btn-primary" type="button" data-testid="share-retry" @click="send"><Icon name="restart" :size="18" />Try again</button>
        </template>
      </template>
      <div class="acts">
        <RouterLink to="/" class="btn btn-ghost">Go to Home</RouterLink>
        <a :href="SHARE_DOCS" target="_blank" rel="noopener" class="btn btn-ghost">Automating with shares</a>
      </div>
    </section>
  </div>
</template>

<style scoped>
.page {
  max-width: 720px;
}
.head {
  margin-bottom: 22px;
}
.head h1 {
  font-size: var(--t-3xl);
  font-stretch: 85%;
}
.sub {
  color: var(--ink-muted);
  margin-top: 6px;
  max-width: 62ch;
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
.hint {
  color: var(--ink-muted);
  margin: 0;
}
.error {
  color: var(--danger);
  margin: 0;
}
.what {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: 8px 16px;
  margin: 0 0 16px;
}
.what dt {
  color: var(--ink-muted);
}
.what dd {
  margin: 0;
}
.wrap {
  overflow-wrap: anywhere;
  white-space: pre-wrap;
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
  margin-top: 4px;
}
</style>
