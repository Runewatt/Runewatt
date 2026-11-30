<script setup lang="ts">
// Settings › This device: Runewatt as an app on this phone, tablet or computer (docs/ui.md, "The app").
import { computed, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import NfcTagsCard from '@/components/settings/NfcTagsCard.vue'
import { app, install, installHow, useNewRelease } from '@/pwa'
import { awake, canFullScreen, setAwake, toggleFullScreen } from '@/wakeLock'
import { deviceName } from '@/ha/passkeys'
import { notificationsProblem, useNotifications, type PushDevice } from '@/stores/notifications'
import { usePhones, type Phone } from '@/stores/phones'
import { useHass } from '@/stores/hass'
import { MOBILE_APP_DOCS, REMOTE_ACCESS_DOCS, SHARE_DOCS } from '@/utils/docs'

const secure = typeof window !== 'undefined' && window.isSecureContext
const how = computed(() => installHow())
const fullScreen = canFullScreen()
const declined = ref(false)

async function installNow() {
  declined.value = !(await install())
}

const notes = useNotifications()
const problem = computed(() => notificationsProblem())
const name = ref(deviceName())
const busy = ref(false)
const said = ref<{ text: string; error: boolean } | null>(null)
/** Which card the last message belongs under. */
const saidIn = ref<'notifications' | 'phones'>('notifications')
const phones = usePhones()
const hass = useHass()
onMounted(() => {
  void notes.refresh()
  void phones.refresh()
})

/** Where a phone is, from its tracker, in words. */
function whereIs(p: Phone): string | null {
  const s = p.device_tracker ? hass.entities[p.device_tracker]?.state : undefined
  if (!s || s === 'unknown' || s === 'unavailable') return null
  return s === 'home' ? 'At home' : s === 'not_home' ? 'Away' : `At ${s}`
}
const testPhone = (p: Phone) =>
  act(async () => {
    saidIn.value = 'phones'
    const r = await phones.test(p)
    if ('error' in r) return r.error
    said.value = {
      text: r.sent === 'local'
        ? `Sent to ${p.device_name} over the app’s own connection.`
        : `Sent to ${p.device_name} through Home Assistant’s push relay. It should arrive in a few seconds.`,
      error: false,
    }
    return ''
  }, '')
const removePhone = (p: Phone) => act(() => ((saidIn.value = 'phones'), phones.remove(p)), `${p.device_name} is removed. Add it again from the app to use it.`)

async function act(f: () => Promise<string | null>, done: string) {
  busy.value = true
  said.value = null
  saidIn.value = 'notifications'
  try {
    const why = await f()
    if (why === null) said.value = { text: done, error: false }
    else if (why) said.value = { text: why, error: true }
  } finally {
    busy.value = false
  }
}
const turnOn = () => act(() => notes.turnOn(name.value.trim() || deviceName()), 'Notifications are on for this device.')
const test = (d: PushDevice) => act(() => notes.test(d), `Sent to ${d.name}. It should arrive in a few seconds.`)
const remove = (d: PushDevice) => act(() => notes.remove(d), `${d.name} won’t get notifications any more.`)
</script>

<template>
  <section class="card" aria-label="The app" data-testid="device">
    <h2><Icon name="download" :size="18" />The app<NewPip id="app" /><NewPip id="last-state" /><NewPip id="share-target" /></h2>
    <p class="hint">
      Install Runewatt to open it from your home screen or app list, in a window of its own. It's this same page, no app store: it
      updates itself with each release and opens at once, even on a slow connection.
    </p>
    <p class="hint" data-testid="last-state">
      Away from home, or while the server restarts, it opens on what your home last showed on this device, and catches up by itself once
      it can reach the server again.
    </p>
    <p class="hint" data-testid="share-hint">
      Installed on Android or a computer, Runewatt is in other apps' share menus: share a page or some text to it, and automations
      listening for <code>mobile_app.share</code> get it. <a :href="SHARE_DOCS" target="_blank" rel="noopener">Automating with shares</a>
    </p>

    <p v-if="app.installed" class="done" data-testid="installed"><Icon name="check" :size="18" />Runewatt is installed on this device, and open as the app now.</p>
    <p v-else-if="!secure" class="hint" data-testid="install-why-not">
      Browsers only install apps from secure pages: an https address, or localhost on the computer Runewatt runs on. Tailscale, Cloudflare
      Tunnel or Pangolin give your home one in a few minutes, with nothing to open on your router. <a :href="REMOTE_ACCESS_DOCS" target="_blank" rel="noopener">Getting an https address</a>
    </p>
    <template v-else-if="how === 'prompt'">
      <button class="btn btn-primary" type="button" data-testid="install" @click="installNow"><Icon name="download" :size="18" />Install Runewatt</button>
      <p v-if="declined" class="hint">Not installed. You can install it later from here, or from the browser's menu.</p>
    </template>
    <ol v-else-if="how === 'ios'" class="steps" data-testid="install-ios">
      <li>Open this page in Safari.</li>
      <li>Tap <strong>Share</strong> <Icon name="share" :size="16" />, then <strong>Add to Home Screen</strong>.</li>
      <li>Tap <strong>Add</strong>. Runewatt is on your home screen.</li>
    </ol>
    <p v-else class="hint" data-testid="install-menu">
      Look in the browser's menu for <strong>Install Runewatt</strong> or <strong>Add to Home screen</strong> (Chrome and Edge also show an install
      button in the address bar). Firefox on a computer doesn't install apps; Firefox on Android does, from its menu.
    </p>
  </section>

  <section class="card" aria-label="Wall tablet" data-testid="wall-tablet">
    <h2><Icon name="monitor" :size="18" />Wall tablet<NewPip id="wall-tablet" /></h2>
    <p class="hint">For a tablet on the wall: keep its screen on while Runewatt is open, and fill the screen with it. Only this device is changed.</p>
    <label v-if="awake.supported" class="toggle">
      <input type="checkbox" :checked="awake.on" data-testid="keep-awake" @change="setAwake(($event.target as HTMLInputElement).checked)" />
      <span>Keep the screen on while Runewatt is open</span>
    </label>
    <p v-else class="hint" data-testid="keep-awake-unsupported">This browser can’t keep the screen on. Set the tablet’s own screen timeout instead.</p>
    <p v-if="awake.on && awake.supported && !awake.held" class="hint" data-testid="keep-awake-refused">
      The browser isn’t keeping the screen on right now. It lets go on low battery or in power saving, and asks again when Runewatt is opened.
    </p>
    <button v-if="fullScreen" class="btn" type="button" data-testid="full-screen" @click="toggleFullScreen"><Icon name="resize" :size="18" />Full screen</button>
  </section>

  <NfcTagsCard />

  <section class="card" aria-label="Notifications" data-testid="notifications">
    <h2><Icon name="alert" :size="18" />Notifications<NewPip id="notifications" /><NewPip id="notification-buttons" /><NewPip id="app-badge" /></h2>
    <p class="hint">
      Get your home's notifications here, from automations and scripts that use the <code>notify.runewatt</code> action: a door left open, the
      dryer finished, someone at the door.
    </p>
    <p v-if="notes.supported === false" class="hint" data-testid="notifications-unsupported">This server doesn’t send notifications.</p>
    <template v-else>
      <p v-if="problem && !notes.thisDevice" class="hint" data-testid="notifications-why-not">
        {{ problem }} <a v-if="!secure" :href="REMOTE_ACCESS_DOCS" target="_blank" rel="noopener">Getting an https address</a>
      </p>
      <div v-else-if="notes.thisDevice" class="row" data-testid="notifications-on">
        <span class="done"><Icon name="check" :size="18" />On for this device, as {{ notes.thisDevice.name }}.</span>
        <button class="btn btn-small" type="button" :disabled="busy" data-testid="test-here" @click="test(notes.thisDevice)">Send a test</button>
      </div>
      <form v-else class="row" @submit.prevent="turnOn">
        <label class="name">
          <span class="hint">Call this device</span>
          <input v-model="name" class="input" maxlength="64" autocomplete="off" />
        </label>
        <button class="btn btn-primary" type="submit" :disabled="busy" data-testid="turn-on"><Icon name="alert" :size="18" />Turn on notifications</button>
      </form>
      <p v-if="said && saidIn === 'notifications'" :class="said.error ? 'error' : 'hint'" role="status" data-testid="notifications-said">{{ said.text }}</p>
      <template v-if="notes.devices.length">
        <h3>Your devices</h3>
        <ul class="devices" data-testid="push-devices">
          <li v-for="d in notes.devices" :key="d.id">
            <span class="who">
              <strong>{{ d.name }}</strong>
              <span v-if="d.id === notes.thisDevice?.id" class="chip">This device</span>
              <span class="hint">{{ d.service }}</span>
            </span>
            <button v-if="d.id !== notes.thisDevice?.id" class="btn btn-small btn-ghost" type="button" :disabled="busy" @click="test(d)">Test</button>
            <button class="btn btn-small btn-ghost" type="button" :disabled="busy" :data-testid="`remove-${d.id}`" @click="remove(d)">
              {{ d.id === notes.thisDevice?.id ? 'Turn off' : 'Remove' }}
            </button>
          </li>
        </ul>
      </template>
    </template>
  </section>

  <section v-if="phones.supported" class="card" aria-label="Phone apps" data-testid="phones">
    <h2><Icon name="monitor" :size="18" />Phone apps<NewPip id="phone-apps" /></h2>
    <p class="hint">
      Home Assistant's apps for iPhone and Android work with Runewatt: sign in with your username and password, and the phone shares its
      battery, steps and where it is, as sensors and a tracker for automations. Each phone gets a notify action for automations to send it
      notifications.<NewPip id="phone-notifications" /> The app shows Runewatt’s screens, signed in with the app’s own sign-in.<NewPip id="phone-app-screens" /> <a :href="MOBILE_APP_DOCS" target="_blank" rel="noopener">How to add a phone</a>
    </p>
    <p v-if="!phones.phones.length" class="hint" data-testid="no-phones">No phones yet.</p>
    <ul v-else class="devices" data-testid="phone-list">
      <li v-for="p in phones.phones" :key="p.webhook_id">
        <span class="who">
          <strong>{{ p.device_name }}</strong>
          <span v-if="whereIs(p)" class="chip">{{ whereIs(p) }}</span>
          <span class="hint">{{ p.model }}, {{ p.os_name }}{{ p.os_version ? ` ${p.os_version}` : '' }} · {{ p.sensors }} sensors</span>
          <span v-if="!p.mine" class="hint">· {{ p.user_name ?? 'someone else' }}</span>
          <span v-if="!p.signed_in" class="hint">· signed out</span>
        </span>
        <button v-if="p.notify && p.signed_in" class="btn btn-small btn-ghost" type="button" :disabled="busy" :title="`Send a notification with ${p.notify}`" :data-testid="`test-phone-${p.webhook_id}`" @click="testPhone(p)">Send a test</button>
        <button class="btn btn-small btn-ghost" type="button" :disabled="busy" :data-testid="`remove-phone-${p.webhook_id}`" @click="removePhone(p)">Remove</button>
      </li>
    </ul>
    <p v-if="said && saidIn === 'phones'" :class="said.error ? 'error' : 'hint'" role="status" data-testid="phones-said">{{ said.text }}</p>
  </section>

  <section class="card" aria-label="Updates">
    <h2><Icon name="restart" :size="18" />Updates</h2>
    <template v-if="app.updateReady">
      <p class="hint">A new version of Runewatt is ready.</p>
      <button class="btn btn-primary" type="button" data-testid="reload" @click="useNewRelease"><Icon name="restart" :size="18" />Reload</button>
    </template>
    <p v-else class="hint">When Runewatt is updated, this device gets the new version the next time it's opened, or offers to reload.</p>
  </section>
</template>

<style scoped>
.toggle {
  display: flex;
  align-items: center;
  gap: 10px;
  cursor: pointer;
}
.toggle input {
  width: 18px;
  height: 18px;
  accent-color: var(--accent);
}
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
.card > .btn {
  justify-self: start;
}
.card h3 {
  font-size: var(--t-m);
  margin: 4px 0 0;
}
.row {
  display: flex;
  flex-wrap: wrap;
  align-items: end;
  gap: 12px;
}
.name {
  display: grid;
  gap: 4px;
  flex: 1 1 200px;
}
.error {
  color: var(--danger);
  margin: 0;
}
.devices {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.devices li {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 0;
  border-top: var(--outline);
}
.who {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 1;
  flex-wrap: wrap;
}
.chip {
  font-size: var(--t-s);
  padding: 1px 8px;
  border-radius: 999px;
  background: var(--accent-soft, var(--surface-2));
}
.done {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
}
.steps {
  margin: 0;
  padding-left: 1.4em;
  display: grid;
  gap: 6px;
}
.steps :deep(svg) {
  vertical-align: -3px;
}
</style>
