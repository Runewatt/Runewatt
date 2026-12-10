import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import type { NetworkView } from '@/plugins/types'
import { useHass } from './hass'
import { useToasts } from './toasts'

/** Everything on the network, from the server's last network scan (Plugins › Network). */
export const useNetwork = defineStore('network', () => {
  const hass = useHass()
  const toasts = useToasts()
  const view = ref<NetworkView | null>(null)
  const scanning = ref(false)

  /** The last scan's hosts, without scanning. */
  async function load() {
    const c = hass.conn
    if (!c) return
    try {
      view.value = await c.sendMessagePromise<NetworkView>({ type: 'runewatt/plugins/network' })
    } catch {
      view.value = null
    }
  }

  /** Scan now (ten seconds or so) and keep what was found. */
  async function scan() {
    const c = hass.conn
    if (!c || scanning.value) return
    scanning.value = true
    try {
      view.value = await c.sendMessagePromise<NetworkView>({ type: 'runewatt/plugins/scan_network' })
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    } finally {
      scanning.value = false
    }
  }

  watch(
    () => hass.conn,
    () => {
      view.value = null
    },
  )

  return { view, scanning, load, scan }
})
