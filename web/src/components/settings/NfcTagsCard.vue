<script setup lang="ts">
// Settings › This device › NFC tags: write a tag, or scan one now (Web NFC, Chrome on Android);
// elsewhere, the address any NFC app can write. docs/ui.md, "NFC tags".
import { onBeforeUnmount, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { sentence } from '@/stores/accounts'
import { slotted, t } from '@/i18n'
import { newTagId, nfcSupported, reportScan, scanTag, tagUrl, writeTag } from '@/nfc'
import { NFC_DOCS } from '@/utils/docs'
import { vBusy } from '@/composables/busy'

const supported = nfcSupported()
const id = ref(newTagId())
const busy = ref<'write' | 'scan' | null>(null)
const said = ref<{ text: string; error: boolean } | null>(null)
let stop: AbortController | null = null

async function run(kind: 'write' | 'scan', f: (signal: AbortSignal) => Promise<string>) {
  if (busy.value) return
  stop?.abort()
  stop = new AbortController()
  busy.value = kind
  said.value = null
  try {
    said.value = { text: await f(stop.signal), error: false }
  } catch (e) {
    if ((e as Error)?.name !== 'AbortError') said.value = { text: sentence(e), error: true }
  } finally {
    busy.value = null
  }
}

const write = () =>
  run('write', async (signal) => {
    const tag = id.value.trim()
    if (!tag) throw new Error(t('nf.need_id'))
    await writeTag(tag, signal)
    id.value = newTagId()
    return t('nf.written', { tag, trigger: t('ak.t.tag') })
  })

const scan = () =>
  run('scan', async (signal) => {
    const tag = await scanTag(signal)
    await reportScan(tag)
    return t('nf.scanned', { tag })
  })

function cancel() {
  stop?.abort()
  busy.value = null
}
onBeforeUnmount(() => stop?.abort())
</script>

<template>
  <section class="card" :aria-label="t('nf.title')" data-testid="nfc">
    <h2><Icon name="qr" :size="18" />{{ t('nf.title') }}<NewPip id="nfc-tags" /></h2>
    <p class="hint">
      {{ t('nf.intro') }}
      <a :href="NFC_DOCS" target="_blank" rel="noopener">{{ t('nf.how') }}</a>
    </p>
    <template v-if="supported">
      <label class="field">
        <span>{{ t('nf.id') }}</span>
        <input v-model="id" class="input" maxlength="128" spellcheck="false" data-testid="nfc-id" />
      </label>
      <div class="row">
        <button v-busy="busy === 'write'" class="btn btn-primary" type="button" :disabled="busy === 'scan'" data-testid="nfc-write" @click="write"><Icon name="edit" :size="18" />{{ t('nf.write') }}</button>
        <button v-busy="busy === 'scan'" class="btn" type="button" :disabled="busy === 'write'" data-testid="nfc-scan" @click="scan"><Icon name="qr" :size="18" />{{ t('nf.scan') }}</button>
      </div>
      <p v-if="busy" class="hint" data-testid="nfc-hold">
        {{ t('nf.hold') }}
        <button class="btn btn-ghost btn-small" type="button" data-testid="nfc-cancel" @click="cancel">{{ t('gen.cancel') }}</button>
      </p>
    </template>
    <p v-else class="hint" data-testid="nfc-unsupported">
      <template v-for="(part, i) in slotted(t('nf.unsupported'))" :key="i"
        ><code v-if="part.slot === 'addr'" class="addr">{{ tagUrl('front-door') }}</code><code v-else-if="part.slot">front-door</code
        ><template v-else>{{ part.text }}</template></template
      >
    </p>
    <p v-if="said" :class="said.error ? 'error' : 'done'" :role="said.error ? 'alert' : 'status'" data-testid="nfc-said">{{ said.text }}</p>
  </section>
</template>

<style scoped>
.card {
  display: grid;
  gap: 12px;
  max-width: 640px;
  margin-bottom: 20px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-l);
  margin: 0;
}
.hint {
  color: var(--ink-muted);
  margin: 0;
}
.field {
  display: grid;
  gap: 4px;
}
.row {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
}
.addr {
  overflow-wrap: anywhere;
}
.error {
  color: var(--danger);
  margin: 0;
}
.done {
  margin: 0;
}
</style>
