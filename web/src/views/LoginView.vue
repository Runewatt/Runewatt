<script setup lang="ts">
import { ref } from 'vue'
import { useHass } from '@/stores/hass'
import { useAppThemeVars } from '@/themes/appVars'
import { demoSite } from '@/utils/demoSite'

const hass = useHass()
// Login is security-critical UI: always the app theme (see themes/appVars.ts).
const appVars = useAppThemeVars()
const url = ref(typeof location !== 'undefined' && location.protocol.startsWith('http') ? location.origin : 'http://homeassistant.local:8123')
const token = ref('')
const error = ref('')
const busy = ref<'demo' | 'live' | null>(null)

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

async function connect() {
  if (!token.value.trim()) {
    error.value = 'Paste a long-lived access token to connect.'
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
      <p class="pitch">Run your home from one calm place. Every integration runs in its own sandbox, and nothing touches your devices until you say so.</p>
    </section>

    <section v-if="demoSite" class="panel" aria-labelledby="connect-title">
      <h2 id="connect-title">The demo house</h2>
      <p v-if="error" class="error" role="alert">{{ error }}</p>
      <button class="btn btn-primary" type="button" :disabled="busy !== null" @click="demo">{{ busy === 'demo' ? 'Opening…' : 'Explore the demo house' }}</button>
      <p class="fine">It runs entirely in your browser. To run your own home, <a href="https://github.com/Runewatt/Runewatt#readme">install Runewatt</a> on your own hardware.</p>
    </section>
    <section v-else class="panel" aria-labelledby="connect-title">
      <h2 id="connect-title">Connect to your home</h2>
      <form class="form" @submit.prevent="connect">
        <label class="field">
          <span>Server address</span>
          <input v-model="url" class="input" type="url" inputmode="url" autocomplete="url" required />
        </label>
        <label class="field">
          <span>Access token</span>
          <input v-model="token" class="input" type="password" autocomplete="current-password" placeholder="Paste a long-lived access token" />
        </label>
        <p v-if="error" class="error" role="alert">{{ error }}</p>
        <button class="btn btn-primary" type="submit" :disabled="busy !== null">{{ busy === 'live' ? 'Connecting…' : 'Connect' }}</button>
      </form>
      <div class="or"><span>or</span></div>
      <button class="btn demo" type="button" :disabled="busy !== null" @click="demo">{{ busy === 'demo' ? 'Opening…' : 'Explore the demo house' }}</button>
      <p class="fine">The demo runs entirely in your browser. Works with Runewatt and Home Assistant servers.</p>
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
