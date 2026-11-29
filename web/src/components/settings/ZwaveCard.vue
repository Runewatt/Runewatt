<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'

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
const busy = ref(false)
const failed = ref('')
const showLog = ref(false)
const log = ref<string[]>([])
const pin = ref('')

async function send(type: string, extra: Record<string, unknown> = {}): Promise<boolean> {
  const c = hass.conn
  if (!c) return false
  busy.value = true
  failed.value = ''
  try {
    emit('update', await c.sendMessagePromise<ZwaveStatus>({ type: `runewatt/radios/zwave/${type}`, ...extra }))
    return true
  } catch (e) {
    failed.value = (e as { message?: string }).message ?? String(e)
    return false
  } finally {
    busy.value = false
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
    failed.value = "The camera didn't open. Paste the code's text instead."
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
  if (!c) return
  failed.value = ''
  // Opened now, while the click still counts, so it isn't taken for a pop-up.
  const tab = window.open('about:blank', '_blank')
  try {
    const { path } = await c.sendMessagePromise<{ path: string }>({ type: 'runewatt/radios/zwave/ui' })
    if (tab) {
      tab.opener = null
      tab.location.href = path
    } else uiLink.value = path
  } catch (e) {
    tab?.close()
    failed.value = (e as { message?: string }).message ?? String(e)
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
const CLASSES: Record<number, string> = {
  2: 'S2 Access Control (locks, garage doors)',
  1: 'S2 Authenticated',
  0: 'S2 Unauthenticated',
  7: 'S0 (older secure devices)',
}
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
      return `Downloading Z-Wave JS UI ${s.version}… ${pct}%`
    }
    case 'starting':
      return 'Starting Z-Wave JS UI…'
    case 'running':
      return s.online ? 'Running' : 'Connecting to the stick…'
    case 'waiting':
      return s.retry_in ? `Stopped. Trying again in ${s.retry_in}s.` : 'Stopped. Trying again…'
    default:
      return 'Off'
  }
})
</script>

<template>
  <section class="card" aria-label="Z-Wave" data-testid="zwave">
    <h2>Z-Wave<NewPip id="zwave" /></h2>
    <p v-if="!status.supported" class="hint">{{ status.why_not }}</p>
    <template v-else-if="!status.enabled">
      <p class="hint">
        Runewatt can run Z-Wave JS UI for your {{ stickName }}: it downloads it once ({{ megabytes }} MB), makes security keys of its own and keeps it
        running. There's no other container to set up.
      </p>
      <div class="actions">
        <button type="button" class="btn btn-primary" :disabled="busy" data-testid="zwave-start" @click="send('start', stick ? { path: stick.path } : {})">
          <Icon name="power" :size="18" />Set up Z-Wave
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
        Your Z-Wave devices show up as entities through the MQTT plugin. Install it from <RouterLink to="/plugins?browse=1">Plugins</RouterLink>; it finds
        Runewatt's broker by itself.
      </p>

      <div v-if="status.prompt?.kind === 'grant'" class="ask" data-testid="zwave-grant">
        <p class="ask-title">The new device asks for secure pairing</p>
        <p class="hint">Grant it what it asks for unless you know better. Locks and garage doors need Access Control.</p>
        <label v-for="c in asked" :key="c" class="check">
          <input v-model="granted" type="checkbox" :value="c" />
          <span>{{ CLASSES[c] ?? `Class ${c}` }}</span>
        </label>
        <div class="actions">
          <button type="button" class="btn btn-primary" :disabled="busy" data-testid="zwave-grant-ok" @click="send('grant', { classes: granted })">Continue</button>
          <button type="button" class="btn btn-small" :disabled="busy" @click="send('stop_pairing')">Cancel</button>
        </div>
      </div>
      <form v-else-if="status.prompt?.kind === 'pin'" class="ask" data-testid="zwave-pin" @submit.prevent="pinOk && send('pin', { pin: pin.trim() })">
        <p class="ask-title">Type the device's PIN</p>
        <p class="hint">
          It's the first five digits of the key on the device, its box or its QR code label (often underlined). The rest should read
          <code class="dsk">{{ dsk }}</code>
        </p>
        <div class="actions">
          <input v-model="pin" class="pin" inputmode="numeric" autocomplete="off" maxlength="5" placeholder="12345" aria-label="PIN" />
          <button type="submit" class="btn btn-primary" :disabled="busy || !pinOk" data-testid="zwave-pin-ok">Add the device</button>
          <button type="button" class="btn btn-small" :disabled="busy" @click="send('stop_pairing')">Cancel</button>
        </div>
      </form>
      <p v-else-if="status.pairing" class="hint pairing" data-testid="zwave-pairing">
        <template v-if="status.pairing === 'adding'">Put the device in pairing mode now: usually its button pressed once or three times, as its instructions say.</template>
        <template v-else>Press the device's pairing button now, as its instructions say for removing or resetting it.</template>
      </p>
      <p v-else-if="status.online" class="hint">
        To add a device, press Add a device, then put it in pairing mode. If it was paired with another hub before, remove it first: Remove a device works for
        any device, whichever hub it was paired with.
      </p>
      <form v-if="qrOpen && status.online && !status.prompt && !status.pairing" class="ask" data-testid="zwave-qr" @submit.prevent="addQr">
        <p class="ask-title">Add a device by its QR code</p>
        <p class="hint">
          The QR code on the device or its box (Z-Wave ones say SmartStart or S2). <template v-if="canScan">Scan it here, or paste</template
          ><template v-else>Paste</template> its text: a long number starting with 90, as a phone's camera app shows it. A secure device is added at once,
          with no PIN to type; a SmartStart one joins by itself once it's powered.
        </p>
        <video v-if="scanning" ref="video" class="scan" muted playsinline data-testid="zwave-qr-video"></video>
        <div class="actions">
          <input v-model="qr" class="qr" inputmode="numeric" autocomplete="off" spellcheck="false" placeholder="9001…" aria-label="QR code text" />
          <button type="submit" class="btn btn-primary" :disabled="busy || !qrOk" data-testid="zwave-qr-ok">Add</button>
          <button v-if="canScan && !scanning" type="button" class="btn btn-small" :disabled="busy" data-testid="zwave-qr-scan" @click="scan">
            <Icon name="camera" :size="18" />Scan
          </button>
          <button v-if="scanning" type="button" class="btn btn-small" @click="stopScan">Stop scanning</button>
          <button type="button" class="btn btn-small" @click="toggleQr">Cancel</button>
        </div>
      </form>
      <p v-if="status.last" class="last" data-testid="zwave-last">{{ status.last }}</p>

      <div class="actions">
        <template v-if="status.online && !status.prompt">
          <button v-if="status.pairing" type="button" class="btn btn-primary" :disabled="busy" data-testid="zwave-stop-pairing" @click="send('stop_pairing')">
            <Icon name="stop" :size="18" />{{ status.pairing === 'adding' ? 'Adding' : 'Removing' }}<template v-if="status.pairing_left">
              for {{ status.pairing_left }}s</template
            >
            · Stop
          </button>
          <template v-else>
            <button type="button" class="btn btn-primary" :disabled="busy" data-testid="zwave-add" @click="send('add')">
              <Icon name="plus" :size="18" />Add a device
            </button>
            <button type="button" class="btn btn-small" :disabled="busy" data-testid="zwave-qr-toggle" @click="toggleQr">
              <Icon name="qr" :size="18" />Add by QR code<NewPip id="zwave-qr" />
            </button>
            <button type="button" class="btn btn-small" :disabled="busy" data-testid="zwave-remove" @click="send('remove')">Remove a device</button>
          </template>
        </template>
        <button v-if="status.state === 'running'" type="button" class="btn btn-small" data-testid="zwave-ui" @click="openUi">
          <Icon name="external" :size="18" />Open Z-Wave JS UI<NewPip id="zwave-ui" />
        </button>
        <button type="button" class="btn btn-small" data-testid="zwave-log-toggle" @click="toggleLog">
          <Icon name="terminal" :size="18" />{{ showLog ? 'Hide the log' : 'Show the log' }}
        </button>
        <button type="button" class="btn btn-small" :disabled="busy" data-testid="zwave-stop" @click="send('stop')">Turn off Z-Wave</button>
      </div>
      <p v-if="uiLink" class="hint" data-testid="zwave-ui-link">
        Your browser didn't open a new tab. <a :href="uiLink" target="_blank" rel="noopener noreferrer">Open Z-Wave JS UI</a>
      </p>
      <p v-if="status.state === 'running'" class="hint small">
        Z-Wave JS UI's own page has what this one doesn't: each device's settings, firmware updates and the network's health.
      </p>
      <pre v-if="showLog" class="log" data-testid="zwave-log">{{ log.length ? log.join('\n') : 'Nothing yet.' }}</pre>
    </template>
    <p v-if="failed" class="bad-text" role="alert">{{ failed }}</p>
    <p class="hint small">
      Z-Wave JS UI is free software (MIT) by its own authors; Runewatt downloads it unchanged, with the Node runtime it needs.
      <a href="https://github.com/Runewatt/Runewatt/blob/main/docs/radios.md" target="_blank" rel="noopener">More about it</a>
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
  font-weight: 700;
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
  font-weight: 700;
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
  font-weight: 700;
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
  font-weight: 700;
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
