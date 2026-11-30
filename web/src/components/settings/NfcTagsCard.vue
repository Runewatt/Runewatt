<script setup lang="ts">
// Settings › This device › NFC tags: write a tag, or scan one now (Web NFC, Chrome on Android);
// elsewhere, the address any NFC app can write. docs/ui.md, "NFC tags".
import { onBeforeUnmount, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { sentence } from '@/stores/accounts'
import { newTagId, nfcSupported, reportScan, scanTag, tagUrl, writeTag } from '@/nfc'
import { NFC_DOCS } from '@/utils/docs'

const supported = nfcSupported()
const id = ref(newTagId())
const busy = ref<'write' | 'scan' | null>(null)
const said = ref<{ text: string; error: boolean } | null>(null)
let stop: AbortController | null = null

async function run(kind: 'write' | 'scan', f: (signal: AbortSignal) => Promise<string>) {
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
    if (!tag) throw new Error('Give the tag an id first.')
    await writeTag(tag, signal)
    id.value = newTagId()
    return `Tag “${tag}” is written. Use it as the trigger of an automation: An NFC tag is scanned.`
  })

const scan = () =>
  run('scan', async (signal) => {
    const tag = await scanTag(signal)
    await reportScan(tag)
    return `Scanned tag “${tag}”.`
  })

function cancel() {
  stop?.abort()
  busy.value = null
}
onBeforeUnmount(() => stop?.abort())
</script>

<template>
  <section class="card" aria-label="NFC tags" data-testid="nfc">
    <h2><Icon name="qr" :size="18" />NFC tags<NewPip id="nfc-tags" /></h2>
    <p class="hint">
      Stick a tag where something should happen, by the front door, say. Holding a phone to it opens Runewatt's page for that tag, even
      with the app closed, and automations with the tag as their trigger run.
      <a :href="NFC_DOCS" target="_blank" rel="noopener">How tags work</a>
    </p>
    <template v-if="supported">
      <label class="field">
        <span>Tag id</span>
        <input v-model="id" class="input" maxlength="128" spellcheck="false" data-testid="nfc-id" />
      </label>
      <div class="row">
        <button class="btn btn-primary" type="button" :disabled="!!busy" data-testid="nfc-write" @click="write"><Icon name="edit" :size="18" />Write a tag</button>
        <button class="btn" type="button" :disabled="!!busy" data-testid="nfc-scan" @click="scan"><Icon name="qr" :size="18" />Scan a tag</button>
      </div>
      <p v-if="busy" class="hint" data-testid="nfc-hold">
        Hold a tag against the back of the phone…
        <button class="btn btn-ghost btn-small" type="button" data-testid="nfc-cancel" @click="cancel">Cancel</button>
      </p>
    </template>
    <p v-else class="hint" data-testid="nfc-unsupported">
      Writing and scanning tags from this page needs Chrome on Android. Any NFC app can write one: have it write the address
      <code class="addr">{{ tagUrl('front-door') }}</code>, with a name of your own in place of <code>front-door</code>.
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
