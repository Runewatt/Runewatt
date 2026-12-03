<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useHass } from '@/stores/hass'
import Icon from '@/components/Icon.vue'

type Account = { registry: string; username: string }
const hass = useHass()
const accounts = ref<Account[]>([])
const registry = ref('ghcr.io')
const username = ref('')
const token = ref('')
const reveal = ref(false)
const busy = ref(false)
const error = ref('')
const notice = ref('')
async function change(remove?: string) {
  if (!hass.conn || busy.value) return
  busy.value = true
  error.value = ''
  notice.value = ''
  try {
    accounts.value = await hass.conn.sendMessagePromise<Account[]>(remove
      ? { type: 'runewatt/plugins/registry_remove_credentials', registry: remove }
      : { type: 'runewatt/plugins/registry_set_credentials', registry: registry.value.trim(), username: username.value.trim(), token: token.value })
    token.value = ''
    reveal.value = false
    notice.value = remove ? 'Credentials removed.' : 'Credentials saved. They will be checked when downloading a plugin.'
  } catch {
    error.value = 'Could not save registry credentials. Check the host, username and token, and your connection.'
  } finally {
    busy.value = false
  }
}
onMounted(async () => {
  try {
    accounts.value = await hass.conn!.sendMessagePromise<Account[]>({ type: 'runewatt/plugins/registry_accounts' })
  } catch {
    error.value = 'Could not load registry accounts.'
  }
})
</script>

<template>
  <details class="registries">
    <summary>Private plugin registries</summary>
    <p>For catalog plugins hosted in a private registry. Credentials are shared by this server, kept out of backups, and never shown again.</p>
    <ul v-if="accounts.length">
      <li v-for="a in accounts" :key="a.registry">
        <span><strong>{{ a.registry }}</strong> · {{ a.username }}</span>
        <button type="button" class="btn btn-small" :disabled="busy" @click="change(a.registry)">Remove</button>
      </li>
    </ul>
    <form @submit.prevent="change()">
      <label>Registry host<input v-model="registry" placeholder="ghcr.io" required maxlength="253" autocomplete="off" autocapitalize="none" spellcheck="false" /></label>
      <label>Username<input v-model="username" required maxlength="128" autocomplete="off" autocapitalize="none" spellcheck="false" /></label>
      <label>Access token
        <span class="secret">
          <input v-model="token" :type="reveal ? 'text' : 'password'" required maxlength="4096" autocomplete="off" data-1p-ignore spellcheck="false" />
          <button type="button" class="btn btn-small" :aria-label="reveal ? 'Hide token' : 'Reveal token'" :aria-pressed="reveal" @click="reveal = !reveal"><Icon :name="reveal ? 'eye-off' : 'eye'" :size="18" /></button>
        </span>
      </label>
      <p>For ghcr.io, use your GitHub username and a <a href="https://github.com/settings/tokens/new?scopes=read:packages" target="_blank" rel="noopener noreferrer">classic personal access token</a> with <code>read:packages</code> and access to the package.</p>
      <button class="btn btn-small" type="submit" :disabled="busy || !token || !username.trim()">{{ busy ? 'Saving…' : 'Save credentials' }}</button>
    </form>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="notice" role="status">{{ notice }}</p>
  </details>
</template>

<style scoped>
.registries { margin-block: 1rem; padding: 1rem; border: 1px solid var(--line); border-radius: var(--radius-m); }
summary { cursor: pointer; font-weight: 700; }
p { color: var(--ink-muted); max-width: 75ch; margin-block: .7rem; }
form { display: grid; gap: .7rem; max-width: 42rem; }
label { display: grid; gap: .3rem; }
input { width: 100%; min-width: 0; padding: .65rem; color: var(--ink); background: var(--surface); border: 1px solid var(--line); border-radius: .4rem; }
.secret { display: flex; gap: .4rem; }
ul { list-style: none; padding: 0; }
li { display: flex; align-items: center; justify-content: space-between; gap: 1rem; margin-block: .5rem; }
</style>
