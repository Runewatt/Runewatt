<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import NewPip from '@/components/NewPip.vue'
import ZwaveCard, { type ZwaveStatus } from '@/components/settings/ZwaveCard.vue'
import { aroundLink, slotted, t, type Key } from '@/i18n'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { openRadioPage } from '@/utils/radioPage'
import { vBusy } from '@/composables/busy'

/** One stick in `runewatt/radios/list`. */
interface Radio {
  path: string
  tty: string
  kind: 'zigbee' | 'zwave' | 'unknown'
  name: string
  adapter: string | null
  usable: boolean
  gid: number | null
}

/** Zigbee2MQTT run by Runewatt, in `runewatt/radios/list`. */
interface ZigbeeStatus {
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
  /** When pairing stops (ms since 1970), while it's on. */
  permit_join_end: number | null
  devices: number | null
}

/** `runewatt/radios/list`. */
interface RadiosView {
  radios: Radio[]
  /** Some serial device directory exists, so an empty list means nothing's plugged in. */
  sees_serial: boolean
  place: 'container' | 'systemd' | 'linux' | 'other'
  /** Missing on servers before v0.3.90. */
  zigbee?: ZigbeeStatus
  /** Missing on servers before v0.3.95. */
  zwave?: ZwaveStatus
}

const hass = useHass()
const plugins = usePlugins()
const view = ref<RadiosView | null>(null)
const unsupported = ref(false)
/** The Zigbee command waiting for the server (`start`, `permit_join`, `stop`), or null. */
const busy = ref<string | null>(null)
const opening = ref(false)
const failed = ref('')
const showLog = ref(false)
const log = ref<string[]>([])
const now = ref(Date.now())

async function load() {
  const c = hass.conn
  if (!c) return
  try {
    view.value = await c.sendMessagePromise<RadiosView>({ type: 'runewatt/radios/list' })
  } catch {
    unsupported.value = true
  }
  if (showLog.value) await loadLog()
}

async function loadLog() {
  const c = hass.conn
  if (!c) return
  try {
    log.value = (await c.sendMessagePromise<{ lines: string[] }>({ type: 'runewatt/radios/zigbee/log' })).lines
  } catch {
    log.value = []
  }
}

async function zigbee(type: string, extra: Record<string, unknown> = {}) {
  const c = hass.conn
  const v = view.value
  if (!c || !v || busy.value) return
  busy.value = type
  failed.value = ''
  try {
    v.zigbee = await c.sendMessagePromise<ZigbeeStatus>({ type: `runewatt/radios/zigbee/${type}`, ...extra })
  } catch (e) {
    failed.value = (e as { message?: string }).message ?? String(e)
  } finally {
    busy.value = null
  }
}

function toggleLog() {
  showLog.value = !showLog.value
  if (showLog.value) void loadLog()
}

/** Zigbee2MQTT's own page, through Runewatt. */
const zigbeeLink = ref('')
async function openZigbeePage() {
  const c = hass.conn
  if (!c || opening.value) return
  failed.value = ''
  opening.value = true
  try {
    zigbeeLink.value = (await openRadioPage(hass, 'zigbee')) ?? ''
  } catch (e) {
    failed.value = (e as { message?: string }).message ?? String(e)
  } finally {
    opening.value = false
  }
}

// Sticks come and go as they're plugged in; Zigbee moves along faster while it's busy.
let timer: ReturnType<typeof setTimeout> | undefined
let clock: ReturnType<typeof setInterval> | undefined
let gone = false
function poll() {
  const s = view.value?.zigbee?.state
  const w = view.value?.zwave
  const busy = s === 'downloading' || s === 'starting' || w?.state === 'downloading' || w?.state === 'starting' || !!w?.pairing || !!w?.prompt
  timer = setTimeout(
    async () => {
      await load()
      if (!gone) poll()
    },
    busy ? 1000 : 5000,
  )
}
onMounted(async () => {
  clock = setInterval(() => (now.value = Date.now()), 1000)
  if (!plugins.installed.length) void plugins.refresh()
  await load()
  if (!gone) poll()
})
onBeforeUnmount(() => {
  gone = true
  clearTimeout(timer)
  clearInterval(clock)
})

const KINDS = computed(() => ({ zigbee: 'Zigbee', zwave: 'Z-Wave', unknown: t('rd.k_serial') }))

/** Lines for the runewatt service in compose that let it see and open USB sticks. */
const compose = `    volumes:
      - /dev:/host/dev:ro
    device_cgroup_rules:
      - "c 166:* rmw"
      - "c 188:* rmw"`
const dockerRun = `--device-cgroup-rule="c 166:* rmw" --device-cgroup-rule="c 188:* rmw" -v /dev:/host/dev:ro`
const systemd = `[Service]
PrivateDevices=no
PrivateUsers=no
DeviceAllow=char-ttyUSB rw
DeviceAllow=char-ttyACM rw
SupplementaryGroups=dialout`

/** Commands and names a sentence shows as code, by the slot it puts them in. */
const CODE: Record<string, string> = {
  up: 'docker compose up -d',
  edit: 'sudo systemctl edit runewatt',
  usermod: 'sudo usermod -aG dialout $USER',
  group: 'dialout',
  run: 'docker run',
  flags: dockerRun,
  rules: 'device_cgroup_rules',
}
const coded = (key: Key, args?: Record<string, string | number>) => slotted(t(key, args))
const mqttParts = computed(() => aroundLink(t('rd.mqtt')))

const blocked = computed(() => view.value?.radios.filter((r) => !r.usable) ?? [])
/** The group ids the blocked sticks belong to, for `group_add`. */
const gids = computed(() => [...new Set(blocked.value.map((r) => r.gid).filter((g): g is number => g !== null))])
const groupAdd = computed(() => `    group_add:\n${gids.value.map((g) => `      - "${g}"`).join('\n')}`)

const z = computed(() => view.value?.zigbee)
/** The Zigbee stick Runewatt would pick, as `runewatt/radios/zigbee/start` does. */
const zigbeeStick = computed(() => {
  const sticks = view.value?.radios.filter((r) => r.kind === 'zigbee') ?? []
  return sticks.find((r) => r.usable) ?? sticks[0]
})
const zigbeeShown = computed(() => !!z.value && (z.value.enabled || !!zigbeeStick.value))
const stickName = computed(() => view.value?.radios.find((r) => r.path === z.value?.stick)?.name ?? zigbeeStick.value?.name ?? t('rd.zigbee_stick'))
const megabytes = computed(() => Math.round((z.value?.download_bytes ?? 0) / 1e6))
/** Seconds of pairing left. */
const joinLeft = computed(() => {
  const end = z.value?.permit_join_end
  return end ? Math.max(0, Math.round((end - now.value) / 1000)) : 0
})
const w = computed(() => view.value?.zwave)
/** The Z-Wave stick Runewatt would pick, as `runewatt/radios/zwave/start` does. */
const zwaveStick = computed(() => {
  const sticks = view.value?.radios.filter((r) => r.kind === 'zwave') ?? []
  return sticks.find((r) => r.usable) ?? sticks[0]
})
const zwaveShown = computed(() => !!w.value && (w.value.enabled || !!zwaveStick.value))
const zwaveStickName = computed(() => view.value?.radios.find((r) => r.path === w.value?.stick)?.name ?? zwaveStick.value?.name ?? t('rd.zwave_stick'))
function zwaveUpdate(s: ZwaveStatus) {
  if (view.value) view.value.zwave = s
}
const hasMqttPlugin = computed(() => plugins.installed.some((p) => p.plugin_id === 'mqtt' || p.plugin_id.endsWith('.mqtt')))
const zigbeeText = computed(() => {
  const s = z.value
  if (!s) return ''
  switch (s.state) {
    case 'downloading': {
      const p = s.progress
      const pct = p && p.total ? Math.floor((p.done / p.total) * 100) : 0
      return t('rd.downloading', { version: s.version, pct })
    }
    case 'starting':
      return t('rd.starting')
    case 'running':
      if (!s.online) return t('rd.starting')
      return t('rd.running', { count: s.devices ?? 0 })
    case 'waiting':
      return s.retry_in ? t('rd.retry_in', { s: s.retry_in }) : t('rd.retrying')
    default:
      return t('sf.off')
  }
})
</script>

<template>
  <p v-if="unsupported" class="note">{{ t('rd.unsupported') }}</p>
  <p v-else-if="!view" class="note">{{ t('rd.looking') }}</p>
  <template v-else>
    <section class="card" :aria-label="t('rd.sticks')">
      <h2>{{ t('rd.sticks') }}<NewPip id="radios" /></h2>
      <p class="hint">{{ t('rd.sticks_p') }}</p>
      <ul v-if="view.radios.length" class="list" data-testid="radios">
        <li v-for="r in view.radios" :key="r.path" :data-kind="r.kind">
          <Icon :name="r.usable ? 'check' : 'alert'" :size="18" :class="r.usable ? 'ok' : 'bad'" />
          <div class="what">
            <span class="name">{{ r.name }}</span>
            <span class="meta">
              <span class="kind">{{ KINDS[r.kind] }}</span>
              <span v-if="!r.usable" class="bad-text">{{ t('rd.not_allowed') }}</span>
            </span>
            <code class="path">{{ r.path }}</code>
          </div>
        </li>
      </ul>
      <p v-else-if="view.place === 'other'" class="note" data-testid="radios-none">{{ t('rd.need_linux') }}</p>
      <p v-else-if="view.sees_serial || view.place !== 'container'" class="note" data-testid="radios-none">{{ t('rd.none') }}</p>
    </section>

    <section v-if="z && zigbeeShown" class="card" aria-label="Zigbee" data-testid="zigbee">
      <h2>Zigbee<NewPip id="zigbee" /></h2>
      <p v-if="!z.supported" class="hint">{{ z.why_not }}</p>
      <template v-else-if="!z.enabled">
        <p class="hint">{{ t('rd.z_offer', { stick: stickName, mb: megabytes }) }}</p>
        <div class="actions">
          <button
            type="button"
            v-busy="busy === 'start'"
            class="btn btn-primary"
            data-testid="zigbee-start"
            @click="zigbee('start', zigbeeStick ? { path: zigbeeStick.path } : {})"
          >
            <Icon name="power" :size="18" />{{ t('rd.z_setup') }}
          </button>
        </div>
      </template>
      <template v-else>
        <p class="zstate" :data-state="z.state" data-testid="zigbee-state">
          <Icon
            :name="z.online ? 'check' : z.state === 'waiting' ? 'alert' : 'clock'"
            :size="18"
            :class="z.online ? 'ok' : z.state === 'waiting' ? 'bad' : ''"
          />
          <span>{{ zigbeeText }}</span>
        </p>
        <progress v-if="z.progress" :value="z.progress.done" :max="z.progress.total" />
        <p v-if="z.error" class="bad-text" data-testid="zigbee-error">{{ z.error }}</p>
        <p class="path-line">
          <code class="path">{{ z.stick }}</code>
        </p>
        <p v-if="z.online && !hasMqttPlugin" class="hint" data-testid="zigbee-mqtt">
          {{ mqttParts[0] }}<RouterLink to="/plugins?browse=1">{{ t('nav.plugins') }}</RouterLink>{{ mqttParts[1] }}
        </p>
        <p v-if="z.online" class="hint">{{ t('rd.pair_hint') }}</p>
        <div class="actions">
          <button
            v-if="z.online"
            type="button"
            v-busy="busy === 'permit_join'"
            class="btn btn-primary"
            :disabled="!!busy && busy !== 'permit_join'"
            data-testid="zigbee-join"
            @click="zigbee('permit_join', { seconds: joinLeft ? 0 : 254 })"
          >
            <Icon :name="joinLeft ? 'stop' : 'plus'" :size="18" />{{ joinLeft ? t('rd.pairing', { s: joinLeft }) : t('rd.pair') }}
          </button>
          <button v-if="z.state === 'running'" v-busy="opening" type="button" class="btn btn-small" data-testid="zigbee-ui" @click="openZigbeePage">
            <Icon name="external" :size="18" />{{ t('rd.open_z') }}<NewPip id="zigbee-ui" />
          </button>
          <button type="button" class="btn btn-small" data-testid="zigbee-log-toggle" @click="toggleLog">
            <Icon name="terminal" :size="18" />{{ showLog ? t('rd.hide_log') : t('rd.show_log') }}
          </button>
          <button v-busy="busy === 'stop'" type="button" class="btn btn-small" :disabled="!!busy && busy !== 'stop'" data-testid="zigbee-stop" @click="zigbee('stop')">{{ t('rd.z_off') }}</button>
        </div>
        <p v-if="zigbeeLink" class="hint" data-testid="zigbee-ui-link">
          {{ t('rd.no_tab') }} <a :href="zigbeeLink" target="_blank" rel="noopener noreferrer">{{ t('rd.open_z') }}</a>
        </p>
        <p v-if="z.state === 'running'" class="hint small">{{ t('rd.z_more') }}</p>
        <pre v-if="showLog" class="log" data-testid="zigbee-log">{{ log.length ? log.join('\n') : t('rd.log_empty') }}</pre>
      </template>
      <p v-if="failed" class="bad-text" role="alert">{{ failed }}</p>
      <p class="hint small">
        {{ t('rd.license') }}
        <a href="https://github.com/Runewatt/Runewatt/blob/main/docs/radios.md" target="_blank" rel="noopener">{{ t('rd.more') }}</a>
      </p>
    </section>

    <ZwaveCard
      v-if="w && zwaveShown"
      :status="w"
      :stick="zwaveStick"
      :stick-name="zwaveStickName"
      :has-mqtt-plugin="hasMqttPlugin"
      @update="zwaveUpdate"
    />

    <section v-if="view.place === 'container' && !view.sees_serial" class="card" :aria-label="t('rd.docker_h')" data-testid="radios-docker">
      <h2>{{ t('rd.docker_h') }}</h2>
      <p class="hint">
        <template v-for="(part, i) in coded('rd.docker_p')" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
      </p>
      <div class="snippet">
        <pre>{{ compose }}</pre>
        <CopyButton :text="compose" small />
      </div>
      <p class="hint">
        <template v-for="(part, i) in coded('rd.docker_run')" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
      </p>
    </section>

    <section v-if="blocked.length" class="card" :aria-label="t('rd.open_h', { count: blocked.length })" data-testid="radios-blocked">
      <h2>{{ t('rd.open_h', { count: blocked.length }) }}</h2>
      <template v-if="view.place === 'container'">
        <p class="hint">
          <template v-for="(part, i) in coded('rd.group_p')" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
        </p>
        <div class="snippet">
          <pre>{{ groupAdd }}</pre>
          <CopyButton :text="groupAdd" small />
        </div>
        <p class="hint">
          <template v-for="(part, i) in coded('rd.group_why', { count: blocked.length })" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
        </p>
      </template>
      <template v-else-if="view.place === 'systemd'">
        <p class="hint">
          <template v-for="(part, i) in coded('rd.systemd_p')" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
        </p>
        <div class="snippet">
          <pre>{{ systemd }}</pre>
          <CopyButton :text="systemd" small />
        </div>
      </template>
      <p v-else class="hint">
        <template v-for="(part, i) in coded('rd.usermod')" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
      </p>
    </section>
  </template>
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
.note,
.hint {
  color: var(--ink-muted);
  margin: 0;
}
.hint {
  font-size: var(--t-s);
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 10px 0;
  border-top: var(--outline);
}
.what {
  flex: 1;
  display: grid;
  gap: 2px;
  min-width: 0;
}
.name {
  font-weight: var(--weight-strong);
}
.meta {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.path {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  word-break: break-all;
}
.ok {
  color: var(--on);
  flex: none;
  margin-top: 2px;
}
.bad {
  color: var(--danger);
  flex: none;
  margin-top: 2px;
}
.bad-text {
  color: var(--danger);
  font-weight: var(--weight-strong);
}
.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.zstate {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  font-weight: var(--weight-strong);
}
.path-line {
  margin: 0;
}
progress {
  width: 100%;
}
.small {
  font-size: var(--t-xs);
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
.snippet {
  display: flex;
  align-items: flex-start;
  gap: 12px;
}
.snippet pre {
  flex: 1;
  margin: 0;
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--fill);
  font-size: var(--t-s);
  overflow-x: auto;
}
</style>
