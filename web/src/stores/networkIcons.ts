import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { useHass } from './hass'
import { useToasts } from './toasts'
import { loadJSON, saveJSON } from '@/utils/storage'
import { deviceIconKey, deviceIdentity } from '@/plugins/deviceIdentity'
import type { NetworkHost } from '@/plugins/types'
import { t } from '@/i18n'

const KEY = 'runewatt.network_icons'
const DEMO_KEY = 'runewatt.demo.network_icons'
const validIcon = (value: unknown): value is string => typeof value === 'string' && /^[a-z][a-z0-9-]{0,47}:[a-z0-9][a-z0-9-]{0,95}$/.test(value)
function parse(value: unknown): Record<string, string> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return {}
  return Object.fromEntries(Object.entries(value).filter(([key, icon]) =>
    /^(mac:[a-f0-9]{12}|host:[a-z0-9._-]{1,253})$/.test(key) && validIcon(icon),
  ).slice(0, 500))
}

/** Personal icon choices follow the account across browsers and the MAC across DHCP changes. */
export const useNetworkIcons = defineStore('network-icons', () => {
  const hass = useHass()
  const toasts = useToasts()
  const choices = ref<Record<string, string>>({})
  const ready = ref(false)
  const saving = ref(false)
  let epoch = 0
  watch(() => [hass.conn, hass.ready, hass.mode], async () => {
    const mine = ++epoch
    const conn = hass.conn
    choices.value = {}; ready.value = false; saving.value = false
    if (!hass.ready) return
    if (hass.mode === 'demo') {
      choices.value = parse(loadJSON(DEMO_KEY, {})); ready.value = true
    } else if (conn) {
      try {
        const result = await conn.sendMessagePromise<{ value: unknown }>({ type: 'frontend/get_user_data', key: KEY })
        if (mine !== epoch) return
        choices.value = parse(result.value); ready.value = true
      } catch { /* An older server can still show automatic icons. */ }
    }
  }, { immediate: true })

  function selected(host: NetworkHost): string {
    const key = deviceIconKey(host)
    return key ? choices.value[key] ?? '' : ''
  }
  const icon = (host: NetworkHost) => selected(host) || deviceIdentity(host).icon

  async function assign(host: NetworkHost, value: string) {
    const key = deviceIconKey(host)
    if (!key || !ready.value || saving.value || (value && !validIcon(value))) return
    const mine = epoch
    const conn = hass.conn
    const demo = hass.mode === 'demo'
    saving.value = true
    try {
      // Merge with the latest account value so another browser's earlier edits survive.
      const current = demo ? choices.value : parse((await conn!.sendMessagePromise<{ value: unknown }>({ type: 'frontend/get_user_data', key: KEY })).value)
      if (mine !== epoch) return
      const next = { ...current }
      if (value) next[key] = value
      else delete next[key]
      if (Object.keys(next).length > 500 || JSON.stringify(next).length > 60_000) throw Error(t('net.icon_limit'))
      if (demo) saveJSON(DEMO_KEY, next)
      else await conn!.sendMessagePromise({ type: 'frontend/set_user_data', key: KEY, value: next })
      if (mine === epoch) choices.value = next
    } catch (e) {
      if (mine === epoch) toasts.push(e instanceof Error ? e.message : String(e), 'error')
    } finally {
      if (mine === epoch) saving.value = false
    }
  }
  return { ready, saving, selected, icon, assign }
})
