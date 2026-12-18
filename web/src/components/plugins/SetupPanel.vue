<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { t, type Key } from '@/i18n'
import type { InstalledPlugin, SetupStatus } from '@/plugins/types'
import ConfigForm from './ConfigForm.vue'
import SetupGuide from './SetupGuide.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import NewPip from '@/components/NewPip.vue'
import Icon from '@/components/Icon.vue'
import { vBusy } from '@/composables/busy'
import { qrMatrix, qrPath } from '@/utils/qr'
import { openHere } from '@/utils/navigate'

const props = defineProps<{ plugin: InstalledPlugin; found?: string[] }>()
const hass = useHass()
const plugins = usePlugins()
const status = ref<SetupStatus | null>(null)
const error = ref('')
const readError = ref('')
const busy = ref(false)
/** Which button's work is under way ('save', 'start' or a setup action's service), for its spinner. */
const acting = ref('')
// The settings as typed in the form, so a setup link can use an address before it's saved.
const typed = ref<Record<string, unknown> | null>(null)
let reading = false
let epoch = 0
const labels: Record<SetupStatus['state'], Key> = {
  installed: 'setup.installed', needs_setup: 'setup.needs_setup', needs_pairing: 'setup.needs_pairing',
  connected: 'setup.connected', unavailable: 'setup.unavailable',
}
const label = computed(() => t(labels[status.value?.state ?? 'installed']))
/** The settings form, saved by the sheet's one Save button along with the permissions. */
const form = ref<InstanceType<typeof ConfigForm> | null>(null)
defineExpose({ form })
const canAct = computed(() => status.value?.runtime === 'running' && !busy.value)
/** The setup action button pressed last: its sign-in link and error show right under it, not
 * at the top of the panel, which is off screen by the time the person reaches the buttons. */
const ran = ref('')
/** Set while this tab goes to the provider's sign-in page. */
const leaving = ref(false)
// Back from the provider's page restores this one as it was left: busy, going nowhere.
function backAgain(e: PageTransitionEvent) {
  if (!e.persisted || !leaving.value) return
  leaving.value = false; busy.value = false; acting.value = ''
  void refresh()
}
window.addEventListener('pageshow', backAgain)
onBeforeUnmount(() => window.removeEventListener('pageshow', backAgain))
const actions = computed(() => props.plugin.setup?.actions ?? [])
const errorAt = computed(() => actions.value.some(a => a.service === ran.value) ? ran.value : '')
const linkAt = computed(() => errorAt.value || actions.value[0]?.service || '')
const authorization = computed(() => canAct.value ? signInLink(status.value) : null)
/** Where Runewatt catches a provider's sign-in redirect for the plugin (`setup.oauth`). */
const OAUTH_CALLBACK = '/api/runewatt/oauth/callback'

/** The provider sign-in page a pairing status points at, if it is safe to open. */
function signInLink(s: SetupStatus | null): { href: string; host: string; caught: boolean } | null {
  const text = s?.authorization_url
  if (s?.state !== 'needs_pairing' || !text || text.length > 4096 || /[\u0000-\u001f\u007f]/.test(text)) return null
  try {
    const url = new URL(text)
    if (url.protocol !== 'https:' || !url.hostname || url.username || url.password || url.hash) return null
    if ([...url.searchParams.keys()].some(key => ['access_token', 'refresh_token', 'id_token', 'client_secret', 'password', 'code', 'token'].includes(key.toLowerCase()))) return null
    const caught = url.searchParams.get('redirect_uri') === window.location.origin + OAUTH_CALLBACK
    return { href: url.href, host: url.hostname, caught }
  } catch { return null }
}

/** An https address without credentials or fragment, for a link the person opens. */
function safeLink(text: string | undefined): URL | null {
  if (!text || text.length > 2048 || /[\u0000-\u001f\u007f]/.test(text)) return null
  try {
    const url = new URL(text)
    return url.protocol === 'https:' && url.hostname && !url.username && !url.password && !url.hash ? url : null
  } catch { return null }
}

// The clock the countdowns run on: the server says how many seconds are left when it answers,
// and the browser counts down from when the answer arrived.
const now = ref(Date.now())
const receivedAt = ref(Date.now())
const left = (seconds: number | undefined) => seconds === undefined ? null : Math.max(0, Math.ceil(seconds - (now.value - receivedAt.value) / 1000))
const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`

// A code or a button press is a pairing step, or the first step of setup.
const pairing = computed(() => status.value?.runtime === 'running' && (status.value.state === 'needs_pairing' || status.value.state === 'needs_setup'))
// The code, address and QR code change only when the server says so; the countdown each second.
const signInShown = computed(() => {
  const s = status.value?.sign_in
  if (!pairing.value || !s?.code) return null
  const url = safeLink(s.url)
  if (!url) return null
  const complete = safeLink(s.url_complete)
  const target = complete && complete.hostname === url.hostname ? complete : url
  const matrix = qrMatrix(target.href, 'M')
  return {
    href: url.href, shown: (url.host + url.pathname).replace(/\/$/, ''), code: s.code, expiresIn: s.expires_in,
    qr: matrix ? { path: qrPath(matrix), size: matrix.length + 8 } : null,
  }
})
const signIn = computed(() => signInShown.value && { ...signInShown.value, left: left(signInShown.value.expiresIn) })
const prompt = computed(() => {
  const p = status.value?.prompt
  if (!pairing.value || !p?.text) return null
  return { text: p.text, left: left(p.expires_in) }
})
const waiting = computed(() => !!signIn.value || !!prompt.value)

async function refresh() {
  if (reading || busy.value || !hass.conn) return
  const current = epoch
  reading = true
  try {
    const next = await hass.conn.sendMessagePromise<SetupStatus>({ type: 'runewatt/plugins/setup_status', plugin_id: props.plugin.plugin_id })
    if (current === epoch) { status.value = next; readError.value = ''; receivedAt.value = now.value = Date.now() }
  } catch (e) {
    if (current === epoch) { status.value = null; readError.value = e instanceof Error ? e.message : String(e) }
  } finally { reading = false }
}

async function action(service: string) {
  if (!canAct.value || !hass.conn) return
  const current = ++epoch
  busy.value = true
  acting.value = service
  error.value = ''
  readError.value = ''
  ran.value = service
  if (service !== props.plugin.setup?.test_service) result.value = null
  status.value = null // Do not leave an old connected result visible while testing.
  try {
    // A sign-in Runewatt catches comes back to this address, so the server needs to know it.
    const oauth = service === props.plugin.setup?.oauth?.start
    const next = await hass.conn.sendMessagePromise<SetupStatus>({
      type: 'runewatt/plugins/setup_action', plugin_id: props.plugin.plugin_id, service,
      ...(oauth ? { origin: window.location.origin } : {}),
    })
    if (current === epoch) {
      status.value = next; error.value = next.action_error ?? ''; receivedAt.value = now.value = Date.now()
      // One click: go to the provider in this tab; it sends the browser back here signed in.
      const link = oauth && !error.value ? signInLink(next) : null
      if (link?.caught) { leaving.value = true; openHere(link.href) }
    }
  } catch (e) {
    if (current === epoch) error.value = e instanceof Error ? e.message : String(e)
  } finally { if (current === epoch && !leaving.value) { busy.value = false; acting.value = '' } }
}

/** What the last Test connection found, shown by its button until the settings change. */
const result = ref<{ ok: boolean; text: string } | null>(null)
const testing = computed(() => acting.value === props.plugin.setup?.test_service)
// Settings typed but not saved yet are saved by Test connection first, so it tests them.
const unsaved = computed(() => !!form.value?.dirty)
const canTest = computed(() => !busy.value && (canAct.value || (unsaved.value && !!form.value?.valid)))

/** Waits for the plugin to run again after its settings were saved (it restarts), up to `ms`. */
async function untilRunning(ms: number) {
  const end = Date.now() + ms
  while (Date.now() < end) {
    await refresh()
    if (status.value?.runtime === 'running') return true
    await new Promise((r) => setTimeout(r, 500))
  }
  return false
}

async function test() {
  const service = props.plugin.setup?.test_service
  if (!service || !canTest.value) return
  result.value = null
  const f = form.value
  if (f?.dirty) {
    if (!f.valid) return
    const current = ++epoch
    busy.value = true
    acting.value = service
    error.value = ''
    readError.value = ''
    let saved = false
    try { saved = await plugins.setConfig(props.plugin, f.collect()) }
    finally { if (current === epoch) busy.value = false }
    if (current !== epoch) return
    if (!saved || !(await untilRunning(15_000))) {
      acting.value = ''
      result.value = { ok: false, text: saved ? t('setup.test_not_running') : error.value }
      return
    }
  }
  await action(service)
  if (status.value) {
    const ok = status.value.state === 'connected' && !error.value
    result.value = { ok, text: ok ? (status.value.detail ?? '') : error.value || status.value.detail || t(labels[status.value.state]) }
  } else result.value = { ok: false, text: error.value }
}
// A result is about the settings it tested.
watch(() => JSON.stringify(typed.value ?? {}), () => { if (!busy.value) result.value = null })

async function save(config: Record<string, unknown>) {
  if (busy.value) return
  const current = ++epoch
  busy.value = true
  acting.value = 'save'
  ran.value = ''
  status.value = null
  error.value = ''
  try {
    await plugins.setConfig(props.plugin, config)
  } finally {
    if (current === epoch) { busy.value = false; acting.value = ''; await refresh() }
  }
}

async function start() {
  if (busy.value) return
  const current = ++epoch
  busy.value = true
  acting.value = 'start'
  ran.value = ''
  // The status stays until the new one comes, so Start stays in its place with its spinner.
  error.value = ''; readError.value = ''
  try { await plugins.setEnabled(props.plugin, true) }
  finally { if (current === epoch) { busy.value = false; acting.value = ''; await refresh() } }
}

/** The settings form, saved by the sheet's one Save button along with the permissions. */
// Saved from the sheet: read the connection again for the new settings.
watch(() => JSON.stringify(props.plugin.config ?? {}), () => { if (!busy.value) void refresh() })

watch(() => props.plugin.plugin_id, () => { typed.value = null; result.value = null; epoch++; status.value = null; error.value = ''; readError.value = ''; busy.value = false; acting.value = ''; ran.value = ''; void refresh() }, { immediate: true })
// Every 5 seconds; every 2 while a code or prompt is showing, so the panel turns to Connected
// soon after the person signs in.
let last = Date.now()
const timer = setInterval(() => {
  now.value = Date.now()
  if (now.value - last >= (waiting.value ? 2000 : 5000)) { last = now.value; void refresh() }
}, 1000)
onBeforeUnmount(() => { epoch++; clearInterval(timer) })
</script>

<template>
  <section v-if="plugin.setup" class="setup-panel" aria-labelledby="setup-title" data-testid="plugin-setup">
    <header><h3 id="setup-title">{{ t('setup.connect_title') }}</h3><span class="setup-state" :class="{ connected: status?.state === 'connected' }" role="status">{{ busy ? t('setup.working') : label }}</span></header>
    <p>{{ plugin.setup.instructions }}</p>
    <SetupGuide :setup="plugin.setup" :config="typed ?? plugin.config" :secrets="plugin.config_secrets" :schema="plugin.config_schema ?? undefined" />
    <p v-if="status?.state === 'installed'" class="hint">{{ t('setup.unverified') }}</p>
    <p v-if="status?.detail && !waiting" class="detail">{{ status.detail }}</p>
    <div v-if="signIn" class="sign-in" data-testid="setup-sign-in">
      <div class="steps">
        <h4>{{ t('setup.code_title') }} <NewPip id="plugin-sign-in-code" /></h4>
        <p>{{ t('setup.code_open') }}</p>
        <a class="where" :href="signIn.href" target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer" data-testid="setup-sign-in-link">{{ signIn.shown }}</a>
        <p>{{ t('setup.code_enter') }}</p>
        <div class="code-row">
          <output class="code" data-testid="setup-code" :class="{ gone: signIn.left === 0 }">{{ signIn.code }}</output>
          <CopyButton :text="signIn.code" small />
        </div>
        <p v-if="signIn.left === 0" class="hint" role="status">{{ t('setup.code_gone') }}</p>
        <p v-else class="hint" role="status">{{ t('setup.code_waiting') }}{{ signIn.left === null ? '' : ` ${t('setup.code_left', { time: clock(signIn.left) })}` }}</p>
      </div>
      <figure v-if="signIn.qr" class="qr">
        <svg :viewBox="`0 0 ${signIn.qr.size} ${signIn.qr.size}`" role="img" :aria-label="t('setup.code_qr')" shape-rendering="crispEdges" data-testid="setup-qr">
          <rect :width="signIn.qr.size" :height="signIn.qr.size" fill="#fff" /><path :d="signIn.qr.path" fill="#000" />
        </svg>
        <figcaption>{{ t('setup.code_scan') }}</figcaption>
      </figure>
    </div>
    <div v-if="prompt" class="prompt" data-testid="setup-prompt">
      <p>{{ prompt.text }}</p>
      <p v-if="prompt.left" class="hint" role="status">{{ t('setup.prompt_left', { time: clock(prompt.left) }) }}</p>
    </div>
    <a v-if="authorization && !linkAt" :href="authorization.href" target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer" data-testid="setup-authorization">{{ t('setup.sign_in', { host: authorization.host }) }}</a>
    <p v-if="(readError || (error && !errorAt)) && !result" class="error" role="alert">{{ readError || error }}</p>
    <button v-if="status && ['disabled', 'stopped'].includes(status.runtime) && !plugin.revoked" type="button" v-busy="acting === 'start'" class="btn btn-ghost" :disabled="busy && acting !== 'start'" @click="start">{{ t('setup.start') }}</button>
    <ConfigForm v-if="plugin.config_schema?.properties && !plugin.config_hidden" ref="form" :schema="plugin.config_schema" :value="plugin.config ?? {}"
      :secrets="plugin.config_secrets" :found="found" :choices="status?.runtime === 'running' ? status.config_choices : undefined" :busy="busy" :saving="acting === 'save'" :setup="plugin.setup" bare @save="save" @draft="typed = $event" />
    <div v-for="a in actions" :key="a.service" class="setup-action">
      <p>{{ a.description }}</p><button v-busy="acting === a.service" type="button" class="btn btn-ghost" :disabled="!canAct && acting !== a.service" @click="action(a.service)">{{ a.title }}</button>
      <a v-if="authorization && linkAt === a.service" class="btn btn-primary" :href="authorization.href" target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer" data-testid="setup-authorization">{{ t('setup.sign_in', { host: authorization.host }) }}</a>
      <p v-if="error && !readError && !result && errorAt === a.service" class="error" role="alert" data-testid="setup-action-error">{{ error }}</p>
    </div>
    <div class="test-row">
      <div class="test-btn">
      <button v-busy="testing" type="button" class="btn btn-primary" data-testid="setup-test" :disabled="!canTest && !testing" @click="test">{{ t(unsaved ? 'setup.save_test' : 'setup.test') }}</button><NewPip id="save-and-test" /></div>
      <p v-if="result" class="result" :class="result.ok ? 'ok' : 'failed'" :role="result.ok ? 'status' : 'alert'" data-testid="setup-test-result">
        <Icon :name="result.ok ? 'check' : 'alert'" :size="18" /><strong>{{ t(result.ok ? 'setup.test_ok' : 'setup.test_failed') }}</strong><span v-if="result.text">{{ result.text }}</span>
      </p>
    </div>
  </section>
</template>

<style scoped>
.setup-panel { display: grid; gap: 12px; min-width: 0; overflow-wrap: anywhere; }
header { display: flex; gap: 10px; align-items: center; flex-wrap: wrap; }
.setup-state { border-radius: var(--radius-pill); padding: 4px 10px; background: var(--surface-2); font-size: var(--t-xs); }
.connected { color: var(--on); }
p { margin: 0; font-size: var(--t-s); line-height: 1.5; }
.hint { color: var(--ink-muted); }
.error { color: var(--danger); }
.detail, .error { white-space: pre-wrap; }
.setup-action { display: grid; gap: 8px; }
.setup-action a { justify-self: start; }
.test-row { display: grid; gap: 10px; }
.test-btn { display: flex; align-items: center; gap: 6px; }
.result { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 8px; padding: 10px 12px; border-radius: var(--radius-m); border: 1px solid currentColor; }
.result strong { font-size: var(--t-m); }
.result span { flex-basis: 100%; color: var(--ink); white-space: pre-wrap; }
.result.ok { color: var(--on); background: color-mix(in srgb, var(--on) 12%, transparent); }
.result.failed { color: var(--danger); background: color-mix(in srgb, var(--danger) 12%, transparent); }
button { justify-self: start; }
.sign-in { display: flex; flex-wrap: wrap; gap: 16px 24px; align-items: flex-start; padding: 16px; border-radius: var(--radius-m); background: var(--surface-2); }
.steps { display: grid; gap: 8px; flex: 1 1 220px; min-width: 0; }
h4 { margin: 0; font-size: var(--t-m); display: flex; gap: 8px; align-items: center; }
.where { font-size: var(--t-l); font-weight: 600; word-break: break-all; }
.code-row { display: flex; gap: 12px; align-items: center; flex-wrap: wrap; }
.code { font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: var(--t-2xl); font-weight: 700; letter-spacing: 0.08em; user-select: all; }
.code.gone { text-decoration: line-through; color: var(--ink-muted); }
.qr { margin: 0; display: grid; gap: 6px; justify-items: center; }
.qr svg { width: 168px; height: 168px; border-radius: 8px; }
.qr figcaption { font-size: var(--t-xs); color: var(--ink-muted); }
.prompt { display: grid; gap: 6px; padding: 12px 16px; border-radius: var(--radius-m); background: var(--surface-2); }
.prompt p:first-child { font-weight: 600; }
</style>
