<script setup lang="ts">
// Found devices with something to do: open the device's own web page, or point it at
// Runewatt's built-in MQTT broker (Tasmota). Devices with neither aren't listed here.
import { computed, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import Sheet from '@/components/Sheet.vue'
import { t } from '@/i18n'
import { usePlugins } from '@/stores/plugins'
import type { FoundDevice } from '@/plugins/types'
import { vBusy } from '@/composables/busy'

const props = defineProps<{ devices: FoundDevice[] }>()
const plugins = usePlugins()
const shown = computed(() => props.devices.filter((d) => d.page || d.setup || d.set_up))

const target = ref<FoundDevice | null>(null)
const password = ref('')
const askPassword = ref(false)
const wrong = ref(false)
const busy = ref(false)

function open(d: FoundDevice) {
  target.value = d
  password.value = ''
  askPassword.value = !!d.setup?.locked
  wrong.value = false
}

async function go() {
  const d = target.value
  if (!d?.address || busy.value) return
  busy.value = true
  try {
    const r = await plugins.setupDevice(d.address, askPassword.value ? password.value : undefined)
    if (r === 'ok') target.value = null
    else if (r === 'needs_password') {
      wrong.value = askPassword.value
      askPassword.value = true
    }
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <ul v-if="shown.length" class="dev-list" data-testid="found-device-list">
    <li v-for="(d, i) in shown" :key="d.address ?? d.label" class="dev">
      <span class="dev-name">{{ d.label }}</span>
      <span v-if="d.address" class="meta">{{ d.address }}</span>
      <a v-if="d.page" class="btn btn-small" :href="d.page" target="_blank" rel="noopener noreferrer" data-testid="device-page">
        <Icon name="link" :size="16" />{{ t('pv.dev_page') }}<NewPip v-if="i === 0" id="device-pages" />
      </a>
      <button v-if="d.setup" class="btn btn-small btn-primary" type="button" data-testid="device-setup" @click="open(d)">{{ t('pv.dev_setup') }}</button>
      <span v-if="d.set_up" class="meta ok" role="status"><Icon name="check" :size="16" />{{ t('pv.dev_set_up') }}</span>
    </li>
  </ul>
  <Sheet :open="!!target" labelledby="dev-setup-title" @close="target = null">
    <form v-if="target" class="setup" data-testid="device-setup-sheet" @submit.prevent="go">
      <h2 id="dev-setup-title">{{ t('pv.setup_h', { name: target.label }) }}</h2>
      <p>{{ t('pv.setup_p') }}</p>
      <p v-if="target.setup?.broker" class="meta">{{ t('pv.setup_now', { broker: target.setup.broker }) }}</p>
      <template v-if="askPassword">
        <label for="dev-setup-pw">{{ t('pv.setup_pw') }}</label>
        <input id="dev-setup-pw" v-model="password" type="password" autocomplete="off" data-autofocus />
        <p class="meta" :class="{ err: wrong }">{{ t(wrong ? 'pv.setup_pw_wrong' : 'pv.setup_pw_hint') }}</p>
      </template>
      <div class="setup-actions">
        <button class="btn" type="button" @click="target = null">{{ t('gen.cancel') }}</button>
        <button v-busy="busy" class="btn btn-primary" type="submit" :disabled="askPassword && !password">{{ t('pv.setup_go') }}</button>
      </div>
    </form>
  </Sheet>
</template>

<style scoped>
.dev-list { list-style: none; margin: 6px 0 0; padding: 0; display: grid; gap: 6px; }
.dev { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 10px; }
.dev-name { font-weight: var(--weight-label); overflow-wrap: anywhere; }
.dev .btn { display: inline-flex; align-items: center; gap: 6px; text-decoration: none; }
.ok { display: inline-flex; align-items: center; gap: 4px; }
.setup { padding: 24px; display: grid; gap: 10px; }
.setup h2 { margin: 0; overflow-wrap: anywhere; }
.setup p { margin: 0; }
.setup input { width: 100%; }
.err { color: var(--danger); }
.setup-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 6px; }
</style>
