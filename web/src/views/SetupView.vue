<script setup lang="ts">
import { ref } from 'vue'
import { useAccounts, MIN_PASSWORD } from '@/stores/accounts'
import { useHass } from '@/stores/hass'
import { useAppThemeVars } from '@/themes/appVars'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'

const accounts = useAccounts()
const hass = useHass()
const appVars = useAppThemeVars()
const username = ref('')
const password = ref('')
const again = ref('')
const error = ref<string | null>(null)
const busy = ref(false)

async function finish() {
  if (busy.value) return
  error.value = null
  if ([...password.value].length < MIN_PASSWORD) error.value = t('ac.e_short', { min: MIN_PASSWORD })
  else if (password.value !== again.value) error.value = t('ac.e_differ')
  if (error.value) return
  const owner = accounts.list.find((a) => a.id === accounts.me?.id)
  if (!owner) return
  busy.value = true
  try {
    error.value = await accounts.setPassword(owner, password.value, username.value)
    if (!error.value) password.value = again.value = ''
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <main class="setup" data-app-theme :style="appVars" data-testid="account-setup">
    <form class="setup-card" @submit.prevent="finish">
      <span class="brand">Runewatt</span>
      <h1>{{ t('setup.title') }}</h1>
      <p>{{ t('setup.explain') }}</p>
      <label class="field">
        <span>{{ t('lg.username') }}</span>
        <input v-model="username" class="input" name="username" autocomplete="username" autocapitalize="none" spellcheck="false" required maxlength="64" :disabled="busy" />
      </label>
      <label class="field">
        <span>{{ t('lg.password') }}</span>
        <input v-model="password" class="input" name="password" type="password" autocomplete="new-password" required :disabled="busy" />
      </label>
      <label class="field">
        <span>{{ t('setup.again') }}</span>
        <input v-model="again" class="input" name="confirm-password" type="password" autocomplete="new-password" required :disabled="busy" />
      </label>
      <p class="hint">{{ t('setup.password_hint') }}</p>
      <p v-if="error" role="alert">{{ error }}</p>
      <button v-busy="busy" class="btn btn-primary" type="submit">{{ t('setup.finish') }}</button>
      <button class="btn btn-ghost" type="button" :disabled="busy" @click="hass.logout()">{{ t('setup.sign_out') }}</button>
    </form>
  </main>
</template>

<style scoped>
.setup { min-height: 100dvh; display: grid; place-items: center; padding: 24px; }
.setup-card { width: 100%; max-width: 440px; display: grid; gap: 18px; }
.brand { color: var(--accent); font-weight: var(--weight-strong); }
h1, p { margin: 0; }
.field { display: grid; gap: 6px; }
.hint { color: var(--ink-muted); font-size: var(--t-s); }
[role="alert"] { color: var(--danger); }
</style>
