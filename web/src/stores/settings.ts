import { defineStore } from 'pinia'
import { ref } from 'vue'
import { HassCommandError } from '@/ha/client'
import type { HassConfig } from '@/ha/types'
import type { SettingValue, SettingsView } from '@/settings/model'
import { useHass } from './hass'
import { useToasts } from './toasts'
import { t } from '@/i18n'

export const useServerSettings = defineStore('serverSettings', () => {
  const hass = useHass()
  const toasts = useToasts()
  const view = ref<SettingsView | null>(null)
  /** null = not asked yet; false = this server or this account can't change settings. */
  const supported = ref<boolean | null>(null)
  const saving = ref(new Set<string>())

  async function refresh() {
    const c = hass.conn
    if (!c) return
    try {
      view.value = await c.sendMessagePromise<SettingsView>({ type: 'runewatt/settings/get' })
      supported.value = true
    } catch (e) {
      // Older servers don't have settings, and they're for admins only.
      if (e instanceof HassCommandError) supported.value = false
      else toasts.push(e instanceof Error ? e.message : String(e), 'error')
    }
  }

  /**
   * Change settings (`null` goes back to the default). Returns the server's error message,
   * or null when saved. Nothing changes if any value is refused.
   */
  async function update(changes: Record<string, SettingValue | null>): Promise<string | null> {
    const c = hass.conn
    if (!c) return t('aus.not_connected')
    const keys = Object.keys(changes)
    keys.forEach((k) => saving.value.add(k))
    try {
      view.value = await c.sendMessagePromise<SettingsView>({ type: 'runewatt/settings/update', changes })
      // The home's name, units and so on are also the core config the rest of the app reads.
      if (view.value.settings.some((s) => keys.includes(s.key) && s.page === 'home')) {
        hass.config = await c.sendMessagePromise<HassConfig>({ type: 'get_config' })
      }
      return null
    } catch (e) {
      return e instanceof Error ? e.message : String(e)
    } finally {
      keys.forEach((k) => saving.value.delete(k))
    }
  }

  return { view, supported, saving, refresh, update }
})
