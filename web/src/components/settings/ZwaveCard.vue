<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { aroundLink, slotted, t, type Key } from '@/i18n'
import { useHass } from '@/stores/hass'
import { openRadioPage } from '@/utils/radioPage'
import { vBusy } from '@/composables/busy'

/** Z-Wave JS UI run by Runewatt, in `runewatt/radios/list`. */
export interface ZwaveStatus {
  version: string
  supported: boolean
  why_not: string | null
  download_bytes: number | null
  enabled: boolean
  stick: string | null
  state: 'off' | 'downloading' | 'starting' | 'running' | 'waiting' | 'unsupported'
  error: string | null
  progress: { done: number; total: number } | null
  retry_in: number | null
  online: boolean
  pairing: 'adding' | 'removing' | null
  pairing_left: number | null
  /** What a secure device being added needs: which security to grant it, or its PIN. */
  prompt: { kind: 'grant'; classes: number[]; client_side_auth: boolean } | { kind: 'pin'; dsk: string } | null
  last: string | null
}

const props = defineProps<{
  status: ZwaveStatus
  /** The Z-Wave stick Runewatt would pick, as `runewatt/radios/zwave/start` does. */
  stick: { path: string; name: string } | undefined
  stickName: string
  hasMqttPlugin: boolean
}>()
const emit = defineEmits<{ update: [status: ZwaveStatus] }>()

const hass = useHass()
/** The Z-Wave command waiting for the server, or null. */
const busy = ref<string | null>(null)
/** Another command is waiting: this one's button can't be pressed meanwhile. */
const other = (type: string) => !!busy.value && busy.value !== type
const opening = ref(false)
const failed = ref('')
const showLog = ref(false)
const log = ref<string[]>([])
const pin = ref('')

async function send(type: string, extra: Record<string, unknown> = {}): Promise<boolean> {
  const c = hass.conn
  if (!c || busy.value) return false
  busy.value = type
  failed.value = ''
  try {
    emit('update', await c.sendMessagePromise<ZwaveStatus>({ type: `runewatt/radios/zwave/${type}`, ...extra }))
    return true
  } catch (e) {
    failed.value = (e as { message?: string }).message ?? String(e)
    return false
  } finally {
    busy.value = null
  }
}

/** Adding by QR code: its text pasted, or read here by the camera where the browser can. */
const qrOpen = ref(false)
const qr = ref('')
const qrOk = computed(() => /^90\d{50,}$/.test(qr.value.replace(/\s+/g, '')))
interface Detector {
  detect(source: HTMLVideoElement): Promise<{ rawValue: string }[]>
}
type DetectorClass = new (o: { formats: string[] }) => Detector
const Barcode = (globalThis as { BarcodeDetector?: DetectorClass }).BarcodeDetector
const canScan = !!Barcode && !!navigator.mediaDevices?.getUserMedia
const scanning = ref(false)
const video = ref<HTMLVideoElement | null>(null)
let stream: MediaStream | null = null
let scanTimer: ReturnType<typeof setTimeout> | null = null
function stopScan() {
  if (scanTimer) clearTimeout(scanTimer)
  scanTimer = null
  stream?.getTracks().forEach((t) => t.stop())
  stream = null
  scanning.value = false
}
async function scan() {
  if (!Barcode) return
  failed.value = ''
  try {
    stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment' } })
  } catch {
    failed.value = t('zw.cam_failed')
    return
  }
  scanning.value = true
  await Promise.resolve()
  const v = video.value
  if (!v) return stopScan()
  v.srcObject = stream
  await v.play().catch(() => {})
  const detector = new Barcode({ formats: ['qr_code'] })
  const look = async () => {
    if (!scanning.value) return
    const found = (await detector.detect(v).catch(() => [])).find((b) => /^90\d{50,}$/.test(b.rawValue))
    if (found) {
      qr.value = found.rawValue
      stopScan()
      await addQr()
    } else scanTimer = setTimeout(look, 250)
  }
  void look()
}
async function addQr() {
  if (!qrOk.value) return
  if (await send('add_qr', { code: qr.value.replace(/\s+/g, '') })) {
    qrOpen.value = false
    qr.value = ''
  }
}
function toggleQr() {
  qrOpen.value = !qrOpen.value
  if (!qrOpen.value) stopScan()
}
onBeforeUnmount(stopScan)

async function loadLog() {
  const c = hass.conn
  if (!c) return
  try {
    log.value = (await c.sendMessagePromise<{ lines: string[] }>({ type: 'runewatt/radios/zwave/log' })).lines
  } catch {
    log.value = []
  }
}
/** Z-Wave JS UI's own page, through Runewatt: a link that works for a few hours while it runs. */
const uiLink = ref('')
async function openUi() {
  const c = hass.conn
  if (!c || opening.value) return
  failed.value = ''
  opening.value = true
  try {
    uiLink.value = (await openRadioPage(hass, 'zwave')) ?? ''
  } catch (e) {
    failed.value = (e as { message?: string }).message ?? String(e)
  } finally {
    opening.value = false
  }
}

function toggleLog() {
  showLog.value = !showLog.value
  if (showLog.value) void loadLog()
}
watch(
  () => props.status,
  () => {
    if (showLog.value) void loadLog()
  },
)

/** Security classes a device can be granted, strongest first. */
const CLASSES: Record<number, Key> = { 2: 'zw.c2', 1: 'zw.c1', 0: 'zw.c0', 7: 'zw.c7' }
const className = (c: number) => (CLASSES[c] ? t(CLASSES[c]) : t('zw.class', { n: c }))
const mqttParts = computed(() => aroundLink(t('zw.mqtt')))
const pinParts = computed(() => slotted(t('zw.pin_p')))
const pairingText = computed(() => {
  const s = props.status
  const key: Key = s.pairing === 'adding' ? (s.pairing_left ? 'zw.adding_for' : 'zw.adding') : s.pairing_left ? 'zw.removing_for' : 'zw.removing'
  return t(key, { s: s.pairing_left ?? 0 })
})
const granted = ref<number[]>([])
watch(
  () => props.status.prompt,
  (p) => {
    if (p?.kind === 'grant') granted.value = [...p.classes]
    if (p?.kind === 'pin') pin.value = ''
  },
  { immediate: true },
)
const asked = computed(() => {
  const p = props.status.prompt
  if (p?.kind !== 'grant') return []
  const order = [2, 1, 0, 7]
  return [...order.filter((c) => p.classes.includes(c)), ...p.classes.filter((c) => !order.includes(c))]
})
/** The device's key without its first five digits, as it's printed. */
const dsk = computed(() => {
  const p = props.status.prompt
  if (p?.kind !== 'pin') return ''
  return p.dsk.startsWith('-') ? `_____${p.dsk}` : p.dsk
})
const pinOk = computed(() => /^\d{5}$/.test(pin.value.trim()))

const megabytes = computed(() => Math.round((props.status.download_bytes ?? 0) / 1e6))
const text = computed(() => {
  const s = props.status
  switch (s.state) {
    case 'downloading': {
      const p = s.progress
      const pct = p && p.total ? Math.floor((p.done / p.total) * 100) : 0
      return t('zw.downloading', { version: s.version, pct })
    }
    case 'starting':
      return t('zw.starting')
    case 'running':
      return s.online ? t('zw.running') : t('zw.connecting')
    case 'waiting':
      return s.retry_in ? t('rd.retry_in', { s: s.retry_in }) : t('rd.retrying')
    default:
      return t('sf.off')
  }
})
</script>

<template>
  <section class="card" aria-label="Z-Wave" data-testid="zwave">
    <h2>Z-Wave<NewPip id="zwave" /></h2>
    <p v-if="!status.supported" class="hint">{{ status.why_not }}</p>
    <template v-else-if="!status.enabled">
      <p class="hint">{{ t('zw.offer', { stick: stickName, mb: megabytes }) }}</p>
      <div class="actions">
        <button type="button" class="btn btn-primary" :disabled="other('start')" v-busy="busy === 'start'" data-testid="zwave-start" @click="send('start', stick ? { path: stick.path } : {})">
          <Icon name="power" :size="18" />{{ t('zw.setup') }}
        </button>
      </div>
    </template>
    <template v-else>
      <p class="zstate" :data-state="status.state" data-testid="zwave-state">
        <Icon
          :name="status.online ? 'check' : status.state === 'waiting' ? 'alert' : 'clock'"
          :size="18"
          :class="status.online ? 'ok' : status.state === 'waiting' ? 'bad' : ''"
        />
        <span>{{ text }}</span>
      </p>
      <progress v-if="status.progress" :value="status.progress.done" :max="status.progress.total" />
      <p v-if="status.error" class="bad-text" data-testid="zwave-error">{{ status.error }}</p>
      <p class="path-line">
        <code class="path">{{ status.stick }}</code>
      </p>
      <p v-if="status.online && !hasMqttPlugin" class="hint" data-testid="zwave-mqtt">
        {{ mqttParts[0] }}<RouterLink to="/plugins?browse=1">{{ t('nav.plugins') }}</RouterLink>{{ mqttParts[1] }}
      </p>

      <div v-if="status.prompt?.kind === 'grant'" class="ask" data-testid="zwave-grant">
        <p class="ask-title">{{ t('zw.grant_h') }}</p>
        <p class="hint">{{ t('zw.grant_p') }}</p>
        <label v-for="c in asked" :key="c" class="check">
          <input data-1p-ignore v-model="granted" type="checkbox" :value="c" />
          <span>{{ className(c) }}</span>
        </label>
        <div class="actions">
          <button type="button" class="btn btn-primary" :disabled="other('grant')" v-busy="busy === 'grant'" data-testid="zwave-grant-ok" @click="send('grant', { classes: granted })">{{ t('zw.continue') }}</button>
          <button type="button" class="btn btn-small" :disabled="other('stop_pairing')" v-busy="busy === 'stop_pairing'" @click="send('stop_pairing')">{{ t('gen.cancel') }}</button>
        </div>
      </div>
      <form v-else-if="status.prompt?.kind === 'pin'" class="ask" data-testid="zwave-pin" @submit.prevent="pinOk && send('pin', { pin: pin.trim() })">
        <p class="ask-title">{{ t('zw.pin_h') }}</p>
        <p class="hint">
          <template v-for="(part, i) in pinParts" :key="i"
            ><code v-if="part.slot" class="dsk">{{ dsk }}</code><template v-else>{{ part.text }}</template></template
          >
        </p>
        <div class="actions">
          <input data-1p-ignore v-model="pin" class="pin" inputmode="numeric" autocomplete="off" maxlength="5" placeholder="12345" :aria-label="t('zw.pin')" />
          <button type="submit" class="btn btn-primary" :disabled="other('pin') || !pinOk" v-busy="busy === 'pin'" data-testid="zwave-pin-ok">{{ t('zw.add_device') }}</button>
          <button type="button" class="btn btn-small" :disabled="other('stop_pairing')" v-busy="busy === 'stop_pairing'" @click="send('stop_pairing')">{{ t('gen.cancel') }}</button>
        </div>
      </form>
      <p v-else-if="status.pairing" class="hint pairing" data-testid="zwave-pairing">
        {{ status.pairing === 'adding' ? t('zw.adding_hint') : t('zw.removing_hint') }}
      </p>
      <p v-else-if="status.online" class="hint">{{ t('zw.add_hint') }}</p>
      <form v-if="qrOpen && status.online && !status.prompt && !status.pairing" class="ask" data-testid="zwave-qr" @submit.prevent="addQr">
        <p class="ask-title">{{ t('zw.qr_h') }}</p>
        <p class="hint">{{ canScan ? t('zw.qr_p_scan') : t('zw.qr_p') }}</p>
        <video v-if="scanning" ref="video" class="scan" muted playsinline data-testid="zwave-qr-video"></video>
        <div class="actions">
          <input data-1p-ignore v-model="qr" class="qr" inputmode="numeric" autocomplete="off" spellcheck="false" placeholder="9001…" :aria-label="t('zw.qr_label')" />
          <button type="submit" class="btn btn-primary" :disabled="other('add_qr') || !qrOk" v-busy="busy === 'add_qr'" data-testid="zwave-qr-ok">{{ t('ed.add') }}</button>
          <button v-if="canScan && !scanning" type="button" class="btn btn-small" :disabled="!!busy" data-testid="zwave-qr-scan" @click="scan">
            <Icon name="camera" :size="18" />{{ t('zw.scan') }}
          </button>
          <button v-if="scanning" type="button" class="btn btn-small" @click="stopScan">{{ t('zw.stop_scan') }}</button>
          <button type="button" class="btn btn-small" @click="toggleQr">{{ t('gen.cancel') }}</button>
        </div>
      </form>
      <p v-if="status.last" class="last" data-testid="zwave-last">{{ status.last }}</p>

      <div class="actions">
        <template v-if="status.online && !status.prompt">
          <button v-if="status.pairing" type="button" class="btn btn-primary" :disabled="other('stop_pairing')" v-busy="busy === 'stop_pairing'" data-testid="zwave-stop-pairing" @click="send('stop_pairing')">
            <Icon name="stop" :size="18" />{{ pairingText }}
          </button>
          <template v-else>
            <button type="button" class="btn btn-primary" :disabled="other('add')" v-busy="busy === 'add'" data-testid="zwave-add" @click="send('add')">
              <Icon name="plus" :size="18" />{{ t('zw.add_btn') }}
            </button>
            <button type="button" class="btn btn-small" :disabled="!!busy" data-testid="zwave-qr-toggle" @click="toggleQr">
              <Icon name="qr" :size="18" />{{ t('zw.qr_btn') }}<NewPip id="zwave-qr" />
            </button>
            <button type="button" class="btn btn-small" :disabled="other('remove')" v-busy="busy === 'remove'" data-testid="zwave-remove" @click="send('remove')">{{ t('zw.remove_btn') }}</button>
          </template>
        </template>
        <button v-if="status.state === 'running'" v-busy="opening" type="button" class="btn btn-small" data-testid="zwave-ui" @click="openUi">
          <Icon name="external" :size="18" />{{ t('zw.open_ui') }}<NewPip id="zwave-ui" />
        </button>
        <button type="button" class="btn btn-small" data-testid="zwave-log-toggle" @click="toggleLog">
          <Icon name="terminal" :size="18" />{{ showLog ? t('rd.hide_log') : t('rd.show_log') }}
        </button>
        <button type="button" class="btn btn-small" :disabled="other('stop')" v-busy="busy === 'stop'" data-testid="zwave-stop" @click="send('stop')">{{ t('zw.off') }}</button>
      </div>
      <p v-if="uiLink" class="hint" data-testid="zwave-ui-link">
        {{ t('rd.no_tab') }} <a :href="uiLink" target="_blank" rel="noopener noreferrer">{{ t('zw.open_ui') }}</a>
      </p>
      <p v-if="status.state === 'running'" class="hint small">{{ t('zw.more') }}</p>
      <pre v-if="showLog" class="log" data-testid="zwave-log">{{ log.length ? log.join('\n') : t('rd.log_empty') }}</pre>
    </template>
    <p v-if="failed" class="bad-text" role="alert">{{ failed }}</p>
    <p class="hint small">
      {{ t('zw.license') }}
      <a href="https://github.com/Runewatt/Runewatt/blob/main/docs/radios.md" target="_blank" rel="noopener">{{ t('rd.more') }}</a>
    </p>
  </section>
</template>

<style scoped>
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
.card h2 {
  font-size: var(--t-l);
}
.hint {
  color: var(--ink-muted);
  margin: 0;
  font-size: var(--t-s);
}
.small {
  font-size: var(--t-xs);
}
.path {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  word-break: break-all;
}
.path-line {
  margin: 0;
}
.ok {
  color: var(--on);
  flex: none;
}
.bad {
  color: var(--danger);
  flex: none;
}
.bad-text {
  color: var(--danger);
  font-weight: var(--weight-strong);
  margin: 0;
}
.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.zstate {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  font-weight: var(--weight-strong);
}
progress {
  width: 100%;
}
.ask {
  display: grid;
  gap: 10px;
  padding: 14px 16px;
  border-radius: var(--radius-m);
  border: 1.5px solid var(--accent);
}
.ask-title {
  margin: 0;
  font-weight: var(--weight-strong);
}
.check {
  display: flex;
  align-items: center;
  gap: 8px;
}
.dsk {
  font-size: var(--t-xs);
  word-break: break-all;
}
.pin {
  width: 8ch;
  min-height: 40px;
  padding: 0 10px;
  border-radius: var(--radius-s, 8px);
  border: 1.5px solid var(--line);
  background: transparent;
  color: var(--ink);
  font-family: var(--mono, ui-monospace, monospace);
  font-size: var(--t-l);
  letter-spacing: 0.1em;
}
.qr {
  flex: 1 1 16ch;
  min-width: 0;
  min-height: 40px;
  padding: 0 10px;
  border-radius: var(--radius-s, 8px);
  border: 1.5px solid var(--line);
  background: transparent;
  color: var(--ink);
  font-family: var(--mono, ui-monospace, monospace);
  font-size: var(--t-s);
}
.scan {
  width: 100%;
  max-height: 280px;
  border-radius: var(--radius-m);
  background: #000;
  object-fit: cover;
}
.pairing {
  color: var(--ink);
  font-weight: var(--weight-strong);
}
.last {
  margin: 0;
  font-size: var(--t-s);
}
.log {
  margin: 0;
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--fill);
  font-size: var(--t-xs);
  max-height: 320px;
  overflow: auto;
  white-space: pre-wrap;
  word-break: break-word;
}
</style>
