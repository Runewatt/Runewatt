<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useHass } from '@/stores/hass'
import { useAppThemeVars } from '@/themes/appVars'
import { demoSite } from '@/utils/demoSite'
import Icon from '@/components/Icon.vue'
import { getPasskey, passkeyProblem } from '@/ha/passkeys'
import { SignInError } from '@/ha/signin'
import { autofillAvailable, offerInAutofill } from '@/ha/autofill'
import { offerPasskey } from '@/stores/passkeyOffer'
import { REMOTE_ACCESS_DOCS } from '@/utils/docs'
import { aroundLink, t } from '@/i18n'

const hass = useHass()
// Login is security-critical UI: always the app theme (see themes/appVars.ts).
const appVars = useAppThemeVars()
const url = ref(typeof location !== 'undefined' && location.protocol.startsWith('http') ? location.origin : 'http://localhost:9288')
const token = ref('')
const username = ref('')
const password = ref('')
/** Signing in with a username and password, or with a pasted access token. */
const how = ref<'password' | 'token'>('password')
const setupRequired = ref(false)
// Read only a public setup hint. The owner token is still required to continue.
watch(url, async (base, _previous, cleanup) => {
  setupRequired.value = false
  if (demoSite) return
  const controller = new AbortController()
  cleanup(() => controller.abort())
  try {
    const response = await fetch(new URL('/auth/providers', base), { signal: controller.signal, cache: 'no-store' })
    if (!response.ok) return
    const providers = await response.json()
    if (controller.signal.aborted) return
    setupRequired.value = providers.runewatt_setup_required === true
    if (setupRequired.value) how.value = 'token'
  } catch { /* An older or unreachable server keeps the normal sign-in form. */ }
}, { immediate: true })
// Signed out by the server (a session ended elsewhere, a token revoked): say so.
const error = ref(hass.signedOutWhy ?? '')
const busy = ref<'demo' | 'live' | 'passkey' | null>(null)
/** Passkeys work here: a browser with them, at an https name (or localhost). */
const passkeys = passkeyProblem() === null
/** Why not, for the hint under the form: only when the browser has passkeys but the address can't. */
const passkeysWhyNot = (() => {
  const why = passkeyProblem()
  return why && !why.includes('support') ? why : null
})()

// Passkeys in the username field's autofill, where the browser offers it (ha/autofill.ts).
let autofill: { stop(): void } | null = null
let useAutofill = false
function startAutofill() {
  autofill?.stop()
  autofill = null
  if (!useAutofill || how.value !== 'password' || demoSite) return
  let chosen = false
  autofill = offerInAutofill(
    async (signal) => {
      await hass.signInWithPasskey(url.value.trim(), async (o) => {
        const c = await getPasskey(o, { conditional: true, signal })
        chosen = true
        busy.value = 'passkey'
        error.value = ''
        return c
      })
    },
    {
      again(e) {
        const picked = chosen
        chosen = false
        if (busy.value === 'passkey') busy.value = null
        if (e instanceof SignInError && e.reason === 'canceled') return true
        // Before one was chosen, a failure is the server not offering passkeys: say nothing.
        if (picked) error.value = (e as Error).message
        return picked
      },
    },
  )
}
onMounted(async () => {
  useAutofill = passkeys && (await autofillAvailable())
  startAutofill()
})
onUnmounted(() => autofill?.stop())
watch(how, startAutofill)
let urlEdited: ReturnType<typeof setTimeout> | undefined
watch(url, () => {
  clearTimeout(urlEdited)
  urlEdited = setTimeout(startAutofill, 800)
})

const demoFine = computed(() => aroundLink(t('lg.demo_fine')))
const worksWith = computed(() => aroundLink(t('lg.works_with')))

// 6×4 windows of a house façade; some light up as the page loads.
const windows = Array.from({ length: 24 }, (_, i) => ({
  lit: [1, 4, 6, 9, 10, 15, 17, 20, 22].includes(i),
  hue: [38, 28, 44, 20, 34][i % 5],
  delay: 300 + ((i * 137) % 900),
}))

async function demo() {
  busy.value = 'demo'
  error.value = ''
  try {
    await hass.connectDemo()
  } catch (e) {
    error.value = (e as Error).message
  } finally {
    busy.value = null
  }
}

async function signIn() {
  if (!username.value.trim() || !password.value) {
    error.value = t('lg.need_both')
    return
  }
  busy.value = 'live'
  error.value = ''
  try {
    await hass.signIn(url.value.trim(), username.value.trim(), password.value)
    autofill?.stop()
    void offerPasskey().catch(() => {})
  } catch (e) {
    error.value = (e as Error).message
    password.value = ''
  } finally {
    busy.value = null
  }
}

async function withPasskey() {
  // The browser takes one passkey request at a time: the waiting autofill one goes first.
  autofill?.stop()
  autofill = null
  busy.value = 'passkey'
  error.value = ''
  try {
    await hass.signInWithPasskey(url.value.trim())
  } catch (e) {
    if (!(e instanceof SignInError && e.reason === 'canceled')) error.value = (e as Error).message
    startAutofill()
  } finally {
    busy.value = null
  }
}

function switchTo(next: 'password' | 'token') {
  how.value = next
  error.value = ''
}

async function connect() {
  if (!token.value.trim()) {
    error.value = t('lg.need_token')
    return
  }
  busy.value = 'live'
  error.value = ''
  try {
    await hass.connectLive(url.value.trim(), token.value.trim())
  } catch (e) {
    error.value = (e as Error).message
  } finally {
    busy.value = null
  }
}
</script>

<template>
  <div class="login" data-app-theme :style="appVars">
    <section class="intro">
      <div class="facade" aria-hidden="true">
        <span
          v-for="(w, i) in windows"
          :key="i"
          class="win"
          :class="{ lit: w.lit }"
          :style="{ '--h': w.hue, animationDelay: `${w.delay}ms` }"
        ></span>
      </div>
      <h1 class="word">Runewatt</h1>
      <p class="pitch">{{ t('lg.pitch') }}</p>
    </section>

    <section v-if="demoSite" class="panel" aria-labelledby="connect-title">
      <h2 id="connect-title">{{ t('lg.demo_title') }}</h2>
      <p v-if="error" class="error" role="alert">{{ error }}</p>
      <button class="btn btn-primary" type="button" :disabled="busy !== null" @click="demo">{{ busy === 'demo' ? t('lg.opening') : t('lg.explore') }}</button>
      <p class="fine">{{ demoFine[0] }}<a href="https://github.com/Runewatt/Runewatt#readme">{{ t('lg.install') }}</a>{{ demoFine[1] }}</p>
    </section>
    <section v-else class="panel" aria-labelledby="connect-title">
      <h2 id="connect-title">{{ t(setupRequired ? 'setup.title' : 'lg.title') }}</h2>
      <p v-if="setupRequired" data-testid="setup-resume">{{ t('setup.verify') }}</p>
      <form v-if="how === 'password'" class="form" data-testid="sign-in" @submit.prevent="signIn">
        <label class="field">
          <span>{{ t('lg.server') }}</span>
          <input v-model="url" class="input" type="url" inputmode="url" autocomplete="url" required />
        </label>
        <label class="field">
          <span>{{ t('lg.username') }}</span>
          <input v-model="username" class="input" type="text" name="username" autocomplete="username webauthn" autocapitalize="none" spellcheck="false" />
        </label>
        <label class="field">
          <span>{{ t('lg.password') }}</span>
          <input v-model="password" class="input" type="password" name="password" autocomplete="current-password" />
        </label>
        <p v-if="error" class="error" role="alert">{{ error }}</p>
        <button class="btn btn-primary" type="submit" :disabled="busy !== null">{{ busy === 'live' ? t('lg.signing_in') : t('lg.sign_in') }}</button>
        <button v-if="passkeys" class="btn passkey" type="button" data-testid="passkey-sign-in" :disabled="busy !== null" @click="withPasskey">
          <Icon name="key" :size="16" />{{ busy === 'passkey' ? t('lg.passkey_waiting') : t('lg.passkey') }}
        </button>
        <p v-if="passkeysWhyNot" class="fine" data-testid="passkey-why-not">
          {{ passkeysWhyNot }} <a :href="REMOTE_ACCESS_DOCS" target="_blank" rel="noopener">{{ t('lg.https_link') }}</a>
        </p>
        <button class="link" type="button" data-testid="use-token" @click="switchTo('token')">{{ t('lg.use_token') }}</button>
        <p class="fine" data-testid="first-time">
          {{ t('lg.first_time', { where: `${t('nav.settings')} › ${t('settings.page.accounts')}` }) }}
        </p>
      </form>
      <form v-else class="form" data-testid="token-sign-in" @submit.prevent="connect">
        <label class="field">
          <span>{{ t('lg.server') }}</span>
          <input v-model="url" class="input" type="url" inputmode="url" autocomplete="url" required />
        </label>
        <label class="field">
          <span>{{ t('lg.token') }}</span>
          <input v-model="token" class="input" type="password" autocomplete="off" :placeholder="t('lg.token_placeholder')" />
        </label>
        <p v-if="error" class="error" role="alert">{{ error }}</p>
        <button class="btn btn-primary" type="submit" :disabled="busy !== null">{{ busy === 'live' ? t('lg.connecting') : t(setupRequired ? 'setup.continue' : 'lg.connect') }}</button>
        <button class="link" type="button" data-testid="use-password" @click="switchTo('password')">{{ t('lg.use_password') }}</button>
      </form>
      <p class="fine">
        {{ worksWith[0] }}<a href="https://runewatt.github.io/Runewatt/">{{ t('lg.explore_link') }}</a>{{ worksWith[1] }}
      </p>
    </section>
  </div>
</template>

<style scoped>
.login {
  min-height: 100dvh;
  display: grid;
  grid-template-columns: 1.2fr minmax(340px, 440px);
  align-items: center;
  gap: clamp(32px, 6vw, 96px);
  padding: clamp(24px, 6vw, 80px);
  max-width: 1280px;
  margin: 0 auto;
}
.facade {
  display: grid;
  grid-template-columns: repeat(6, 1fr);
  gap: 10px;
  width: min(300px, 70%);
  margin-bottom: 36px;
}
.win {
  aspect-ratio: 3 / 4;
  border-radius: 6px 6px 3px 3px;
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
}
.win.lit {
  animation: light-up 700ms var(--ease-out) both;
}
@keyframes light-up {
  from {
    background: var(--surface);
    box-shadow: none;
  }
  to {
    background: hsl(var(--h) 100% 70%);
    box-shadow: 0 0 calc(18px * var(--glow-k)) hsl(var(--h) 100% 62% / 0.55);
  }
}
.word {
  font-size: clamp(4rem, 12vw, 9.5rem);
  font-weight: 700;
  font-stretch: 75%;
  letter-spacing: -0.015em;
  line-height: 0.85;
}
.pitch {
  margin-top: 22px;
  font-size: var(--t-l);
  color: var(--ink-muted);
  max-width: 34ch;
}
.panel {
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  border-radius: var(--radius-l);
  padding: clamp(22px, 3vw, 34px);
  display: grid;
  gap: 18px;
}
.panel h2 {
  font-size: var(--t-xl);
}
.form {
  display: grid;
  gap: 14px;
}
.error {
  color: var(--danger);
  font-size: var(--t-s);
  font-weight: 700;
}
.or {
  display: flex;
  align-items: center;
  gap: 12px;
  color: var(--ink-faint);
  font-size: var(--t-s);
}
.or::before,
.or::after {
  content: '';
  flex: 1;
  height: 1px;
  background: var(--line);
}
.link {
  justify-self: start;
  padding: 0;
  border: 0;
  background: none;
  color: var(--ink-muted);
  font-size: var(--t-s);
  text-decoration: underline;
  text-underline-offset: 3px;
  cursor: pointer;
}
.link:hover {
  color: var(--ink);
}
.passkey {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  background: transparent;
  border: 1.5px solid var(--line);
}
.demo {
  background: transparent;
  border: 1.5px solid var(--line);
}
.fine {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
@media (max-width: 860px) {
  .login {
    grid-template-columns: 1fr;
    align-items: start;
  }
}
</style>
