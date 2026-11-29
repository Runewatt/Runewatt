<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'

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

/** `runewatt/radios/list`. */
interface RadiosView {
  radios: Radio[]
  /** Some serial device directory exists, so an empty list means nothing's plugged in. */
  sees_serial: boolean
  place: 'container' | 'systemd' | 'linux' | 'other'
}

const hass = useHass()
const view = ref<RadiosView | null>(null)
const unsupported = ref(false)

async function load() {
  const c = hass.conn
  if (!c) return
  try {
    view.value = await c.sendMessagePromise<RadiosView>({ type: 'runewatt/radios/list' })
  } catch {
    unsupported.value = true
  }
}

// Sticks come and go as they're plugged in.
let timer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
  void load()
  timer = setInterval(() => void load(), 5000)
})
onBeforeUnmount(() => clearInterval(timer))

const KINDS = { zigbee: 'Zigbee', zwave: 'Z-Wave', unknown: 'USB serial adapter' }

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

const blocked = computed(() => view.value?.radios.filter((r) => !r.usable) ?? [])
/** The group ids the blocked sticks belong to, for `group_add`. */
const gids = computed(() => [...new Set(blocked.value.map((r) => r.gid).filter((g): g is number => g !== null))])
const groupAdd = computed(() => `    group_add:\n${gids.value.map((g) => `      - "${g}"`).join('\n')}`)
</script>

<template>
  <p v-if="unsupported" class="note">This server can't look for USB sticks. Update Runewatt to v0.3.89 or later.</p>
  <p v-else-if="!view" class="note">Looking for USB sticks…</p>
  <template v-else>
    <section class="card" aria-label="USB sticks">
      <h2>USB sticks<NewPip id="radios" /></h2>
      <p class="hint">
        Zigbee and Z-Wave sticks plugged into this machine. Runewatt finds them by name, so it doesn't matter which port they're in.
      </p>
      <ul v-if="view.radios.length" class="list" data-testid="radios">
        <li v-for="r in view.radios" :key="r.path" :data-kind="r.kind">
          <Icon :name="r.usable ? 'check' : 'alert'" :size="18" :class="r.usable ? 'ok' : 'bad'" />
          <div class="what">
            <span class="name">{{ r.name }}</span>
            <span class="meta">
              <span class="kind">{{ KINDS[r.kind] }}</span>
              <span v-if="!r.usable" class="bad-text">Runewatt isn't allowed to open it</span>
            </span>
            <code class="path">{{ r.path }}</code>
          </div>
        </li>
      </ul>
      <p v-else-if="view.place === 'other'" class="note" data-testid="radios-none">USB sticks need Runewatt on Linux.</p>
      <p v-else-if="view.sees_serial || view.place !== 'container'" class="note" data-testid="radios-none">
        No USB sticks are plugged in. Plug one in and it shows up here.
      </p>
    </section>

    <section v-if="view.place === 'container' && !view.sees_serial" class="card" aria-label="Let Runewatt see USB sticks" data-testid="radios-docker">
      <h2>Let Runewatt see USB sticks</h2>
      <p class="hint">
        Runewatt runs in a container that can't see this machine's USB devices. Add these lines to the runewatt service in your compose file,
        then run <code>docker compose up -d</code>. They cover every Zigbee and Z-Wave stick, wherever and whenever it's plugged in, so there's
        nothing to look up.
      </p>
      <div class="snippet">
        <pre>{{ compose }}</pre>
        <CopyButton :text="compose" small />
      </div>
      <p class="hint">
        With <code>docker run</code>, add <code>{{ dockerRun }}</code>.
      </p>
    </section>

    <section v-if="blocked.length" class="card" aria-label="Let Runewatt open the sticks" data-testid="radios-blocked">
      <h2>Let Runewatt open {{ blocked.length === 1 ? 'the stick' : 'the sticks' }}</h2>
      <template v-if="view.place === 'container'">
        <p class="hint">Add this to the runewatt service in your compose file too, then run <code>docker compose up -d</code>:</p>
        <div class="snippet">
          <pre>{{ groupAdd }}</pre>
          <CopyButton :text="groupAdd" small />
        </div>
        <p class="hint">
          It's the group that owns the {{ blocked.length === 1 ? 'stick' : 'sticks' }} on this machine. Missing
          <code>device_cgroup_rules</code> also stops Runewatt opening them.
        </p>
      </template>
      <template v-else-if="view.place === 'systemd'">
        <p class="hint">Runewatt's service is locked down. Run <code>sudo systemctl edit runewatt</code>, add this, and restart it:</p>
        <div class="snippet">
          <pre>{{ systemd }}</pre>
          <CopyButton :text="systemd" small />
        </div>
      </template>
      <p v-else class="hint">
        Add the user Runewatt runs as to the group that owns the sticks (usually <code>dialout</code>):
        <code>sudo usermod -aG dialout $USER</code>, then sign in again and restart Runewatt.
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
  font-weight: 700;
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
  font-weight: 700;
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
