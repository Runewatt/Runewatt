<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'

/** `runewatt/ha_bridge/status`. */
interface BridgeStatus {
  state: 'off' | 'connecting' | 'connected' | 'error'
  enabled: boolean
  url: string
  ha_version: string | null
  location_name: string | null
  entities: number
  actions: number
  error: string | null
  since: string | null
  retry_at: string | null
}

const hass = useHass()
const settings = useServerSettings()
const status = ref<BridgeStatus | null>(null)
const busy = ref(false)

async function load(type = 'runewatt/ha_bridge/status') {
  const c = hass.conn
  if (!c) return
  try {
    status.value = await c.sendMessagePromise<BridgeStatus>({ type })
  } catch {
    // An older server without bridge mode: say nothing.
    status.value = null
  }
}

let timer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
  void load()
  timer = setInterval(() => void load(), 2000)
})
onBeforeUnmount(() => clearInterval(timer))
// A setting just changed: show its effect without waiting for the next poll.
watch(
  () => settings.view,
  () => setTimeout(() => void load(), 300),
)

async function reconnect() {
  busy.value = true
  await load('runewatt/ha_bridge/reconnect')
  setTimeout(() => (busy.value = false), 1500)
}

const plural = (n: number, one: string, many: string) => `${n.toLocaleString()} ${n === 1 ? one : many}`
const time = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit', second: '2-digit' })

const headline = computed(() => {
  const s = status.value
  if (!s) return ''
  switch (s.state) {
    case 'off':
      return 'Bridge is off'
    case 'connecting':
      return 'Connecting to Home Assistant…'
    case 'connected':
      return 'Connected to Home Assistant'
    case 'error':
      // No retry planned means something is missing, not that a connection failed.
      return s.retry_at ? 'Not connected' : 'Not set up yet'
  }
  return ''
})

const detail = computed(() => {
  const s = status.value
  if (!s) return ''
  switch (s.state) {
    case 'off':
      return 'Turn it on below, then give Home Assistant’s address and an access token.'
    case 'connecting':
      return s.url
    case 'connected':
      return [
        s.location_name && `“${s.location_name}”`,
        s.ha_version && `version ${s.ha_version}`,
        plural(s.entities, 'entity mirrored', 'entities mirrored'),
        s.actions > 0 && plural(s.actions, 'action offered', 'actions offered'),
      ]
        .filter(Boolean)
        .join(' · ')
    case 'error': {
      const why = s.error ? s.error.charAt(0).toUpperCase() + s.error.slice(1) : 'Something went wrong.'
      const end = /[.!?]$/.test(why) ? '' : '.'
      return `${why}${end}${s.retry_at ? ` Trying again at ${time(s.retry_at)}.` : ''}`
    }
  }
  return ''
})
</script>

<template>
  <section v-if="status" class="bridge" :class="status.state" aria-label="Connection status" data-testid="ha-bridge-status">
    <span class="mark" aria-hidden="true">
      <Icon :name="status.state === 'connected' ? 'check' : status.state === 'error' ? 'alert' : status.state === 'connecting' ? 'restart' : 'link'" :size="20" />
    </span>
    <div class="text" role="status" aria-live="polite">
      <p class="headline">{{ headline }}</p>
      <p class="detail">{{ detail }}</p>
    </div>
    <button v-if="status.state === 'error' && status.retry_at" type="button" class="btn btn-small" :disabled="busy" @click="reconnect">
      <Icon name="restart" :size="16" />Try now
    </button>
  </section>
</template>

<style scoped>
.bridge {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 16px 20px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.mark {
  flex: none;
  display: grid;
  place-items: center;
  width: 40px;
  height: 40px;
  border-radius: 50%;
  background: var(--surface-2);
  color: var(--ink-muted);
}
.connected .mark {
  background: color-mix(in srgb, var(--on) 18%, transparent);
  color: var(--on);
}
.error .mark {
  background: var(--warn-soft);
  color: var(--warn);
}
.connecting .mark :deep(svg) {
  animation: spin 1.2s linear infinite;
}
@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}
@media (prefers-reduced-motion: reduce) {
  .connecting .mark :deep(svg) {
    animation: none;
  }
}
.text {
  flex: 1;
  min-width: 0;
}
.headline {
  margin: 0;
  font-weight: 700;
}
.detail {
  margin: 2px 0 0;
  font-size: var(--t-s);
  color: var(--ink-muted);
  overflow-wrap: anywhere;
}
.btn {
  flex: none;
}
/* Phones: the button goes under the words, lined up with them. */
@media (max-width: 520px) {
  .bridge {
    flex-wrap: wrap;
    padding: 14px 16px;
  }
  .text {
    flex-basis: calc(100% - 54px);
  }
  .btn {
    margin-left: 54px;
  }
}
</style>
