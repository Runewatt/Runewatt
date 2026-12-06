import { defineStore } from 'pinia'
import { computed, ref, watch } from 'vue'
import { HassCommandError } from '@/ha/client'
import type { HassConfig } from '@/ha/types'
import { localize, type SettingValue, type SettingsView } from '@/settings/model'
import { useHass } from './hass'
import { useToasts } from './toasts'
import { t } from '@/i18n'

export const useServerSettings = defineStore('serverSettings', () => {
  const hass = useHass()
  const toasts = useToasts()
  /** As the server sent it, in English. */
  const raw = ref<SettingsView | null>(null)
  /** In the app's language. */
  const view = computed(() => raw.value && localize(raw.value))
  /** null = not asked yet; false = this server or this account can't change settings. */
  const supported = ref<boolean | null>(null)
  const saving = ref(new Set<string>())

  async function refresh() {
    const c = hass.conn
    if (!c) return
    try {
      raw.value = await c.sendMessagePromise<SettingsView>({ type: 'runewatt/settings/get' })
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
      raw.value = await c.sendMessagePromise<SettingsView>({ type: 'runewatt/settings/update', changes })
      // The home's name, units and so on are also the core config the rest of the app reads.
      if (raw.value.settings.some((s) => keys.includes(s.key) && s.page === 'home')) {
        hass.config = await c.sendMessagePromise<HassConfig>({ type: 'get_config' })
      }
      return null
    } catch (e) {
      return e instanceof Error ? e.message : String(e)
    } finally {
      keys.forEach((k) => saving.value.delete(k))
    }
  }

  const applying = ref(false)
  const pending = computed(() => raw.value?.restart_pending ?? [])
  watch(() => hass.status, (status) => { if (status === 'connected') { applying.value = false; void refresh() } })
  async function apply() {
    if (!hass.conn || applying.value) return
    applying.value = true
    try {
      await hass.conn.sendMessagePromise({ type: 'runewatt/settings/apply' })
      if (hass.mode === 'demo') { applying.value = false; await refresh(); return }
      toasts.push(t('srv.applying'), 'info')
    } catch (e) {
      applying.value = false
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    }
  }
  return { view, supported, saving, refresh, update, pending, applying, apply }
})
