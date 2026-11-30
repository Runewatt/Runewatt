<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useHass } from '@/stores/hass'

// A code card running (docs/code-cards.md): the card's own code runs in a sandboxed frame, in an
// origin of its own, with a token that holds what the card declares and this viewer may do, both.
// This component only fetches the card and its token and hands them to the frame. It never runs
// the card's code and never uses the token itself.
//
// Used by the dashboard's code card and by the editor's preview, which passes the source being
// written: it runs with the saved card's token, so a preview can't do more than the saved card.
const props = defineProps<{ cardId: string; source?: string; config?: Record<string, unknown>; label?: string }>()
const hass = useHass()

const root = ref<HTMLElement | null>(null)
const frame = ref<HTMLIFrameElement | null>(null)
const problem = ref<string | null>(null)
const name = ref('')
const ready = ref(false)
let source = ''
let token = ''
let renewTimer: ReturnType<typeof setTimeout> | undefined
let resize: ResizeObserver | null = null

const base = computed(() => hass.httpSession?.()?.baseUrl ?? '')
const src = computed(() => `${base.value}/api/code_cards/frame`)

/** The dashboard's colors as the frame names them (`--rw-<name>` there). */
const THEME_VARS: Record<string, string> = {
  text: '--ink',
  muted: '--ink-muted',
  surface: '--surface-2',
  border: '--line',
  accent: '--accent',
  'accent-ink': '--accent-ink',
  danger: '--danger',
  warn: '--warn',
}
function theme(): Record<string, string> {
  const out: Record<string, string> = {}
  if (!root.value) return out
  const style = getComputedStyle(root.value)
  for (const [k, v] of Object.entries(THEME_VARS)) {
    const value = style.getPropertyValue(v).trim()
    if (value) out[k] = value
  }
  // A frame whose light or dark differs from the page's isn't see-through.
  const scheme = style.colorScheme
  if (scheme === 'light' || scheme === 'dark') out.scheme = scheme
  return out
}
const size = () => ({ width: root.value?.clientWidth ?? 0, height: root.value?.clientHeight ?? 0 })
const config = () => JSON.parse(JSON.stringify(props.config ?? {})) as Record<string, unknown>

/** To the frame only. Its origin is opaque, so it can't be named: the window is checked instead. */
function post(m: Record<string, unknown>) {
  frame.value?.contentWindow?.postMessage(m, '*')
}

const why = (e: unknown) => (e && typeof e === 'object' && 'message' in e ? String((e as { message: unknown }).message) : '') || 'This code card can’t run.'

async function fetchToken(): Promise<string | null> {
  const c = hass.conn
  if (!c) return null
  try {
    const r = await c.sendMessagePromise<{ token: string; expires_at: string | null }>({ type: 'runewatt/code_cards/token', card_id: props.cardId })
    // Renewed five minutes before it runs out, and never more often than once a minute.
    clearTimeout(renewTimer)
    const left = r.expires_at ? Date.parse(r.expires_at) - Date.now() : 3600_000
    renewTimer = setTimeout(renew, Math.max(60_000, left - 300_000))
    return r.token
  } catch (e) {
    problem.value = why(e)
    return null
  }
}
async function renew() {
  const t = await fetchToken()
  if (t) {
    token = t
    post({ rw: 'token', token })
  }
}

/**
 * The frame asks for a token when its connection was closed: the server revokes a card's tokens
 * when the card is changed or deleted, and every card's when code cards are turned off. So the
 * card is fetched again first: a changed card starts afresh, and a deleted one says so.
 */
async function tokenAsked() {
  if (props.source === undefined && hass.conn) {
    let card: { name: string; source: string }
    try {
      card = await hass.conn.sendMessagePromise<{ name: string; source: string }>({ type: 'runewatt/code_cards/get', card_id: props.cardId })
    } catch (e) {
      problem.value = why(e)
      return
    }
    if (card.source !== source) {
      name.value = card.name
      source = card.source
      ready.value = false
      await nextTick()
      const t = await fetchToken()
      if (!t) return
      token = t
      ready.value = true
      return
    }
  }
  await renew()
}

function onMessage(e: MessageEvent) {
  if (!frame.value || e.source !== frame.value.contentWindow) return
  const m = (e.data ?? {}) as { rw?: string }
  if (m.rw === 'ready') post({ rw: 'start', source, token, config: config(), theme: theme(), size: size() })
  else if (m.rw === 'token') void tokenAsked()
}

async function load() {
  if (hass.mode === 'share') return void (problem.value = 'Code cards aren’t shared.')
  if (hass.mode !== 'live' || !hass.conn) return void (problem.value = 'Code cards run on your Runewatt server, not in the demo.')
  if (base.value && new URL(base.value, location.href).origin !== location.origin) {
    return void (problem.value = 'Code cards show only in the app Runewatt itself serves.')
  }
  if (props.source !== undefined) source = props.source
  else {
    try {
      const card = await hass.conn.sendMessagePromise<{ name: string; source: string }>({ type: 'runewatt/code_cards/get', card_id: props.cardId })
      name.value = card.name
      source = card.source
    } catch (e) {
      problem.value = why(e)
      return
    }
  }
  const t = await fetchToken()
  if (!t) return
  token = t
  ready.value = true
}

onMounted(() => {
  window.addEventListener('message', onMessage)
  if (typeof ResizeObserver !== 'undefined' && root.value) {
    let queued = false
    resize = new ResizeObserver(() => {
      if (queued) return
      queued = true
      requestAnimationFrame(() => {
        queued = false
        post({ rw: 'size', size: size() })
      })
    })
    resize.observe(root.value)
  }
  void load()
})
onBeforeUnmount(() => {
  window.removeEventListener('message', onMessage)
  clearTimeout(renewTimer)
  resize?.disconnect()
})
watch(
  () => props.config,
  () => post({ rw: 'config', config: config() }),
  { deep: true },
)
</script>

<template>
  <div ref="root" class="code-frame">
    <p v-if="problem" class="problem" data-testid="code-card-problem">{{ problem }}</p>
    <iframe
      v-else-if="ready"
      ref="frame"
      class="frame"
      sandbox="allow-scripts"
      referrerpolicy="no-referrer"
      :src="src"
      :title="label || name || 'Code card'"
    />
  </div>
</template>

<style scoped>
.code-frame {
  flex: 1;
  display: flex;
  min-height: 0;
}
.frame {
  flex: 1;
  width: 100%;
  min-height: 0;
  border: 0;
  background: transparent;
}
.problem {
  margin: 0;
  padding: var(--card-pad, 14px);
  color: var(--ink-muted);
  font-size: var(--t-s);
}
</style>
