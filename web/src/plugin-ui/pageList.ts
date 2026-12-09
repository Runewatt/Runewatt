import { defineStore } from 'pinia'
import { computed, ref, watch } from 'vue'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { readerLanguage } from '@/i18n'
import type { PluginPage } from './types'

/** Every plugin interface the server knows about, in the reader's language, kept current as
 *  plugins come and go. The nav shows its "Plugin pages" place only once a plugin has a page. */
export const usePluginPages = defineStore('pluginPages', () => {
  const hass = useHass()
  const plugins = usePlugins()
  const all = ref<PluginPage[]>([])
  const error = ref('')
  let epoch = 0

  async function refresh() {
    const n = ++epoch
    if (!hass.conn || !hass.ready || hass.mode === 'share') {
      all.value = []
      return
    }
    try {
      const list = await hass.conn.sendMessagePromise<PluginPage[]>({ type: 'runewatt/plugin_ui/list', language: readerLanguage.value })
      if (n !== epoch) return
      // A server (or test double) with nothing to say gives no list: that's no pages, not a broken menu.
      all.value = Array.isArray(list) ? list : []
      error.value = ''
    } catch (e) {
      // Older servers have no plugin interfaces.
      if (n !== epoch) return
      all.value = []
      error.value = e instanceof Error ? e.message : String(e)
    }
  }

  watch(
    () => [hass.conn, hass.ready, readerLanguage.value, plugins.installed.map((p) => `${p.plugin_id}:${p.version}:${p.status}`).join()],
    () => void refresh(),
    { immediate: true },
  )

  /** Pages that stand on their own, listed under Plugin pages. */
  const pages = computed(() => all.value.filter((p) => p.placements.includes('page')))
  return { all, pages, error, refresh }
})
