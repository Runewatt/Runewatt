// Plugin updates held for the owner's OK that they said "Not now" to, by plugin and version. The plugin's card keeps
// saying the update waits, but the navigation stops counting that version; a later release counts again. Kept with
// the account like what's new (frontend/set_user_data, see news.ts), so it's said once, not once per browser; the
// demo keeps a browser copy.
import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { loadJSON, saveJSON } from '@/utils/storage'
import { useHass } from './hass'

export const LATER_KEY = 'runewatt.plugin_updates'

interface LaterRecord {
  /** The version of each plugin's update put off, by plugin id. */
  later: Record<string, string>
}

function normalize(v: unknown): Record<string, string> {
  const later = (v as Partial<LaterRecord> | null)?.later
  if (!later || typeof later !== 'object') return {}
  return Object.fromEntries(Object.entries(later).filter(([, ver]) => typeof ver === 'string'))
}

export const usePluginUpdates = defineStore('pluginUpdates', () => {
  const hass = useHass()
  const later = ref<Record<string, string>>({})
  /** The account's copy has been read, so changes go there too. */
  let synced = false
  let epoch = 0

  watch(
    () => [hass.conn, hass.ready, hass.mode] as const,
    async () => {
      const current = ++epoch
      synced = false
      later.value = {}
      if (!hass.ready || hass.mode === 'share') return
      if (hass.mode === 'demo') {
        later.value = normalize(loadJSON<unknown>(LATER_KEY, null))
        return
      }
      const c = hass.conn
      if (!c) return
      try {
        const got = await c.sendMessagePromise<{ value: unknown } | null>({ type: 'frontend/get_user_data', key: LATER_KEY })
        if (current !== epoch) return
        later.value = { ...normalize(got?.value ?? null), ...later.value }
        synced = true
      } catch {
        // No account storage: what's put off holds for this visit.
      }
    },
    { immediate: true },
  )

  function save() {
    const value: LaterRecord = { later: later.value }
    if (hass.mode === 'demo') saveJSON(LATER_KEY, value)
    else if (synced) void hass.conn?.sendMessagePromise({ type: 'frontend/set_user_data', key: LATER_KEY, value }).catch(() => {})
  }

  /** "Not now": stop counting this version of the plugin's update on the navigation. */
  function putOff(id: string, version: string) {
    if (later.value[id] === version) return
    later.value = { ...later.value, [id]: version }
    save()
  }

  /** Whether the owner put off this version of the plugin's update. */
  const putOffNow = (id: string, version: string) => later.value[id] === version

  return { later, putOff, putOffNow }
})
