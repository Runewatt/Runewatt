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
import { slotted, t } from '@/i18n'
import { MOBILE_APP_DOCS, REMOTE_ACCESS_DOCS, SHARE_DOCS } from '@/utils/docs'
import { vBusy } from '@/composables/busy'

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
/** The pressed button's key while its request waits for the server, or null. */
const busy = ref<string | null>(null)
/** Another button is waiting: this one can't be pressed meanwhile. */
const other = (key: string) => !!busy.value && busy.value !== key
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
  return s === 'home' ? t('dv.at_home') : s === 'not_home' ? t('dv.away') : t('dv.at', { zone: s })
}
const testPhone = (p: Phone) =>
  act(`test-phone:${p.webhook_id}`, async () => {
    saidIn.value = 'phones'
    const r = await phones.test(p)
    if ('error' in r) return r.error
    said.value = {
      text: r.sent === 'local'
        ? t('dv.sent_local', { name: p.device_name })
        : t('dv.sent_relay', { name: p.device_name }),
      error: false,
    }
    return ''
  }, '')
const removePhone = (p: Phone) => act(`remove-phone:${p.webhook_id}`, () => ((saidIn.value = 'phones'), phones.remove(p)), t('dv.phone_removed', { name: p.device_name }))

async function act(key: string, f: () => Promise<string | null>, done: string) {
  if (busy.value) return
  busy.value = key
  said.value = null
  saidIn.value = 'notifications'
  try {
    const why = await f()
    if (why === null) said.value = { text: done, error: false }
    else if (why) said.value = { text: why, error: true }
  } finally {
    busy.value = null
  }
}
const turnOn = () => act('turn-on', () => notes.turnOn(name.value.trim() || deviceName()), t('dv.on'))
const test = (d: PushDevice) => act(`test:${d.id}`, () => notes.test(d), t('dv.sent', { name: d.name }))
const remove = (d: PushDevice) => act(`remove:${d.id}`, () => notes.remove(d), t('dv.off', { name: d.name }))
</script>

<template>
  <section class="card" :aria-label="t('dv.app')" data-testid="device">
    <h2><Icon name="download" :size="18" />{{ t('dv.app') }}<NewPip id="app" /><NewPip id="last-state" /><NewPip id="share-target" /></h2>
    <p class="hint">
      {{ t('dv.install_p') }}
    </p>
    <p class="hint" data-testid="last-state">
      {{ t('dv.last_state') }}
    </p>
    <p class="hint" data-testid="share-hint">
      <template v-for="(part, i) in slotted(t('dv.share_p'))" :key="i"
        ><code v-if="part.slot">mobile_app.share</code><template v-else>{{ part.text }}</template></template
      >{{ ' ' }}
      <a :href="SHARE_DOCS" target="_blank" rel="noopener">{{ t('dv.share_link') }}</a>
    </p>

    <p v-if="app.installed" class="done" data-testid="installed"><Icon name="check" :size="18" />{{ t('dv.installed') }}</p>
    <p v-else-if="!secure" class="hint" data-testid="install-why-not">
      {{ t('dv.secure_p') }}
      <a :href="REMOTE_ACCESS_DOCS" target="_blank" rel="noopener">{{ t('dv.https') }}</a>
    </p>
    <template v-else-if="how === 'prompt'">
      <button class="btn btn-primary" type="button" data-testid="install" @click="installNow"><Icon name="download" :size="18" />{{ t('dv.install') }}</button>
      <p v-if="declined" class="hint">{{ t('dv.declined') }}</p>
    </template>
    <ol v-else-if="how === 'ios'" class="steps" data-testid="install-ios">
      <li>{{ t('dv.ios1') }}</li>
      <li>
        <template v-for="(part, i) in slotted(t('dv.ios2'))" :key="i"
          ><template v-if="part.slot === 'share'"><strong>{{ t('dv.ios_share') }}</strong> <Icon name="share" :size="16" /></template
          ><strong v-else-if="part.slot">{{ t('dv.ios_add') }}</strong><template v-else>{{ part.text }}</template></template
        >
      </li>
      <li>
        <template v-for="(part, i) in slotted(t('dv.ios3'))" :key="i"
          ><strong v-if="part.slot">{{ t('dv.ios_add_btn') }}</strong><template v-else>{{ part.text }}</template></template
        >
      </li>
    </ol>
    <p v-else class="hint" data-testid="install-menu">
      <template v-for="(part, i) in slotted(t('dv.menu_p'))" :key="i"
        ><strong v-if="part.slot === 'install'">{{ t('dv.install') }}</strong><strong v-else-if="part.slot">{{ t('dv.menu_add') }}</strong
        ><template v-else>{{ part.text }}</template></template
      >
    </p>
  </section>

  <section class="card" :aria-label="t('dv.wall')" data-testid="wall-tablet">
    <h2><Icon name="monitor" :size="18" />{{ t('dv.wall') }}<NewPip id="wall-tablet" /></h2>
    <p class="hint">{{ t('dv.wall_p') }}</p>
    <label v-if="awake.supported" class="toggle">
      <input type="checkbox" :checked="awake.on" data-testid="keep-awake" @change="setAwake(($event.target as HTMLInputElement).checked)" />
      <span>{{ t('dv.keep_awake') }}</span>
    </label>
    <p v-else class="hint" data-testid="keep-awake-unsupported">{{ t('dv.awake_unsupported') }}</p>
    <p v-if="awake.on && awake.supported && !awake.held" class="hint" data-testid="keep-awake-refused">
      {{ t('dv.awake_refused') }}
    </p>
    <button v-if="fullScreen" class="btn" type="button" data-testid="full-screen" @click="toggleFullScreen"><Icon name="resize" :size="18" />{{ t('dv.full') }}</button>
  </section>

  <NfcTagsCard />

  <section class="card" data-testid="notifications">
    <h2><Icon name="alert" :size="18" />{{ t('dv.notes') }}<NewPip id="notifications" /><NewPip id="notification-buttons" /><NewPip id="app-badge" /></h2>
    <p class="hint">
      <template v-for="(part, i) in slotted(t('dv.notes_p'))" :key="i"
        ><code v-if="part.slot">notify.runewatt</code><template v-else>{{ part.text }}</template></template
      >
    </p>
    <p v-if="notes.supported === false" class="hint" data-testid="notifications-unsupported">{{ t('dv.no_server') }}</p>
    <template v-else>
      <p v-if="problem && !notes.thisDevice" class="hint" data-testid="notifications-why-not">
        {{ problem }} <a v-if="!secure" :href="REMOTE_ACCESS_DOCS" target="_blank" rel="noopener">{{ t('dv.https') }}</a>
      </p>
      <div v-else-if="notes.thisDevice" class="row" data-testid="notifications-on">
        <span class="done"><Icon name="check" :size="18" />{{ t('dv.on_as', { name: notes.thisDevice.name }) }}</span>
        <button v-busy="busy === `test:${notes.thisDevice.id}`" class="btn btn-small" type="button" :disabled="other(`test:${notes.thisDevice.id}`)" data-testid="test-here" @click="test(notes.thisDevice)">{{ t('dv.send_test') }}</button>
      </div>
      <form v-else class="row" @submit.prevent="turnOn">
        <label class="name">
          <span class="hint">{{ t('dv.call') }}</span>
          <input v-model="name" class="input" maxlength="64" autocomplete="off" />
        </label>
        <button v-busy="busy === 'turn-on'" class="btn btn-primary" type="submit" data-testid="turn-on"><Icon name="alert" :size="18" />{{ t('dv.turn_on') }}</button>
      </form>
      <p v-if="said && saidIn === 'notifications'" :class="said.error ? 'error' : 'hint'" role="status" data-testid="notifications-said">{{ said.text }}</p>
      <template v-if="notes.devices.length">
        <h3>{{ t('dv.yours') }}</h3>
        <ul class="devices" data-testid="push-devices">
          <li v-for="d in notes.devices" :key="d.id">
            <span class="who">
              <strong>{{ d.name }}</strong>
              <span v-if="d.id === notes.thisDevice?.id" class="chip">{{ t('settings.page.device') }}</span>
              <span class="hint">{{ d.service }}</span>
            </span>
            <button v-if="d.id !== notes.thisDevice?.id" v-busy="busy === `test:${d.id}`" class="btn btn-small btn-ghost" type="button" :disabled="other(`test:${d.id}`)" @click="test(d)">{{ t('dv.test') }}</button>
            <button v-busy="busy === `remove:${d.id}`" class="btn btn-small btn-ghost" type="button" :disabled="other(`remove:${d.id}`)" :data-testid="`remove-${d.id}`" @click="remove(d)">
              {{ d.id === notes.thisDevice?.id ? t('dv.turn_off') : t('ap.remove') }}
            </button>
          </li>
        </ul>
      </template>
    </template>
  </section>

  <section v-if="phones.supported" class="card" :aria-label="t('dv.phones')" data-testid="phones">
    <h2><Icon name="mdi:cellphone" :size="18" />{{ t('dv.phones') }}<NewPip id="phone-apps" /></h2>
    <p class="hint">
      {{ t('dv.phones_p1') }}<NewPip id="phone-notifications" /> {{ t('dv.phones_p2') }}<NewPip id="phone-app-screens" />{{ ' ' }}
      <a :href="MOBILE_APP_DOCS" target="_blank" rel="noopener">{{ t('dv.add_phone') }}</a>
    </p>
    <p v-if="!phones.phones.length" class="hint" data-testid="no-phones">{{ t('dv.no_phones') }}</p>
    <ul v-else class="devices" data-testid="phone-list">
      <li v-for="p in phones.phones" :key="p.webhook_id">
        <span class="who">
          <strong>{{ p.device_name }}</strong>
          <span v-if="whereIs(p)" class="chip">{{ whereIs(p) }}</span>
          <span class="hint">{{ t('dv.phone_line', { model: p.model, os: p.os_version ? `${p.os_name} ${p.os_version}` : p.os_name, count: p.sensors }) }}</span>
          <span v-if="!p.mine" class="hint">· {{ p.user_name ?? t('dv.someone') }}</span>
          <span v-if="!p.signed_in" class="hint">· {{ t('dv.signed_out') }}</span>
        </span>
        <button v-if="p.notify && p.signed_in" v-busy="busy === `test-phone:${p.webhook_id}`" class="btn btn-small btn-ghost" type="button" :disabled="other(`test-phone:${p.webhook_id}`)" :title="t('dv.send_with', { notify: p.notify })" :data-testid="`test-phone-${p.webhook_id}`" @click="testPhone(p)">{{ t('dv.send_test') }}</button>
        <button v-busy="busy === `remove-phone:${p.webhook_id}`" class="btn btn-small btn-ghost" type="button" :disabled="other(`remove-phone:${p.webhook_id}`)" :data-testid="`remove-phone-${p.webhook_id}`" @click="removePhone(p)">{{ t('ap.remove') }}</button>
      </li>
    </ul>
    <p v-if="said && saidIn === 'phones'" :class="said.error ? 'error' : 'hint'" role="status" data-testid="phones-said">{{ said.text }}</p>
  </section>

  <section class="card" :aria-label="t('dv.updates')">
    <h2><Icon name="restart" :size="18" />{{ t('dv.updates') }}</h2>
    <template v-if="app.updateReady">
      <p class="hint">{{ t('dv.ready') }}</p>
      <button class="btn btn-primary" type="button" data-testid="reload" @click="useNewRelease"><Icon name="restart" :size="18" />{{ t('dv.reload') }}</button>
    </template>
    <p v-else class="hint">{{ t('dv.updates_p') }}</p>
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
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  padding: 8px 0;
  border-top: var(--outline);
}
.who {
  display: flex;
  align-items: center;
  gap: 4px 8px;
  /* On a narrow screen the buttons go under the phone instead of squeezing it. */
  flex: 1 1 16rem;
  flex-wrap: wrap;
}
.chip {
  font-size: var(--t-s);
  padding: 1px 8px;
  border-radius: var(--radius-pill);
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
