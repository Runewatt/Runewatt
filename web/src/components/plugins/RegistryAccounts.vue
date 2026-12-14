<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useHass } from '@/stores/hass'
import Icon from '@/components/Icon.vue'
import { vBusy } from '@/composables/busy'
import { slotted, t } from '@/i18n'

type Account = { registry: string; username: string }
const hass = useHass()
const accounts = ref<Account[]>([])
const registry = ref('ghcr.io')
const username = ref('')
const token = ref('')
const reveal = ref(false)
/** The form to add one shows only once asked for: the saved ones are what this mostly shows. */
const adding = ref(false)
const loaded = ref(false)
const busy = ref(false)
/** The registry being removed, or '' while saving one: whose button shows the spinner. */
const acting = ref<string | null>(null)
const error = ref('')
const notice = ref('')
async function change(remove?: string) {
  if (!hass.conn || busy.value) return
  busy.value = true
  acting.value = remove ?? ''
  error.value = ''
  notice.value = ''
  try {
    accounts.value = await hass.conn.sendMessagePromise<Account[]>(remove
      ? { type: 'runewatt/plugins/registry_remove_credentials', registry: remove }
      : { type: 'runewatt/plugins/registry_set_credentials', registry: registry.value.trim(), username: username.value.trim(), token: token.value })
    token.value = ''
    reveal.value = false
    if (!remove) adding.value = false
    notice.value = t(remove ? 'rg.removed' : 'rg.saved')
  } catch {
    error.value = t('rg.save_failed')
  } finally {
    busy.value = false
    acting.value = null
  }
}
onMounted(async () => {
  try {
    accounts.value = await hass.conn!.sendMessagePromise<Account[]>({ type: 'runewatt/plugins/registry_accounts' })
  } catch {
    error.value = t('rg.load_failed')
  }
  loaded.value = true
})
</script>

<template>
  <section class="registries" data-testid="registries" aria-labelledby="rg-h">
    <h3 id="rg-h"><Icon name="shield" :size="16" /> {{ t('rg.h') }}</h3>
    <p>{{ t('rg.p') }}</p>
    <ul v-if="accounts.length">
      <li v-for="a in accounts" :key="a.registry">
        <span><strong>{{ a.registry }}</strong> · {{ a.username }}</span>
        <button v-busy="acting === a.registry" type="button" class="btn btn-small" :disabled="busy && acting !== a.registry" @click="change(a.registry)">{{ t('rg.remove') }}</button>
      </li>
    </ul>
    <p v-else-if="loaded && !error" class="none">{{ t('rg.none') }}</p>
    <button v-if="!adding" type="button" class="btn btn-small" data-testid="registry-add" @click="adding = true; notice = ''"><Icon name="plus" :size="16" />{{ t('rg.add') }}</button>
    <form v-else @submit.prevent="change()">
      <label>{{ t('rg.host') }}<input v-model="registry" data-autofocus placeholder="ghcr.io" required maxlength="253" autocomplete="off" autocapitalize="none" spellcheck="false" /></label>
      <label>{{ t('rg.user') }}<input v-model="username" required maxlength="128" autocomplete="off" autocapitalize="none" spellcheck="false" /></label>
      <label>{{ t('rg.token') }}
        <span class="secret">
          <input v-model="token" :type="reveal ? 'text' : 'password'" required maxlength="4096" autocomplete="off" data-1p-ignore spellcheck="false" />
          <button type="button" class="btn btn-small" :aria-label="t(reveal ? 'rg.hide' : 'rg.reveal')" :aria-pressed="reveal" @click="reveal = !reveal"><Icon :name="reveal ? 'eye-off' : 'eye'" :size="18" /></button>
        </span>
      </label>
      <p>
        <template v-for="(s, i) in slotted(t('rg.hint'))" :key="i"
          ><a v-if="s.slot === 'link'" href="https://github.com/settings/tokens/new?scopes=read:packages" target="_blank" rel="noopener noreferrer">{{ t('rg.link') }}</a
          ><code v-else-if="s.slot === 'scope'">read:packages</code><template v-else>{{ s.text }}</template></template
        >
      </p>
      <div class="row">
        <button v-busy="acting === ''" class="btn btn-small btn-primary" type="submit" :disabled="(busy && acting !== '') || !token || !username.trim()">{{ t('rg.save') }}</button>
        <button class="btn btn-small" type="button" @click="adding = false; token = ''; reveal = false">{{ t('gen.cancel') }}</button>
      </div>
    </form>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-if="notice" role="status">{{ notice }}</p>
  </section>
</template>

<style scoped>
h3 { display: flex; align-items: center; gap: 8px; font-size: var(--t-m); margin: 0; }
p { color: var(--ink-muted); font-size: var(--t-s); max-width: 75ch; margin-block: .5rem .8rem; }
.row { display: flex; gap: .5rem; }
form { display: grid; gap: .7rem; max-width: 42rem; }
label { display: grid; gap: .3rem; }
input { width: 100%; min-width: 0; padding: .65rem; color: var(--ink); background: var(--surface); border: 1px solid var(--line); border-radius: .4rem; }
.secret { display: flex; gap: .4rem; }
ul { list-style: none; padding: 0; display: grid; gap: 6px; margin: 0 0 .8rem; }
li { display: flex; align-items: center; justify-content: space-between; gap: 1rem; padding: 6px 6px 6px 12px; border-radius: var(--radius-s); background: var(--surface-2); }
</style>
