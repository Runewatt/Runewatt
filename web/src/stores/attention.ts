// Counts of what needs the owner's attention, shown as a number on the navigation's places:
// for Plugins, plugins waiting to be set up and plugins that stopped working. The server
// pushes them now and whenever they change (runewatt/plugins/attention).
import { defineStore } from 'pinia'
import { computed, ref, watch } from 'vue'
import { useHass } from './hass'

export interface AttentionMessage {
  plugins?: { setup?: number; broken?: number }
}

export const useAttention = defineStore('attention', () => {
  const hass = useHass()
  const plugins = ref({ setup: 0, broken: 0 })
  let epoch = 0
  let unsubscribe: (() => void) | undefined

  function apply(m: AttentionMessage) {
    plugins.value = { setup: Math.max(0, m.plugins?.setup ?? 0), broken: Math.max(0, m.plugins?.broken ?? 0) }
  }

  watch(
    () => [hass.conn, hass.ready, hass.mode] as const,
    async () => {
      const current = ++epoch
      unsubscribe?.()
      unsubscribe = undefined
      plugins.value = { setup: 0, broken: 0 }
      if (!hass.ready || !hass.conn || hass.mode === 'share') return
      try {
        const stop = await hass.conn.subscribeMessage<AttentionMessage>((m) => {
          if (current === epoch) apply(m)
        }, { type: 'runewatt/plugins/attention' })
        if (current !== epoch) stop()
        else unsubscribe = stop
      } catch {
        /* An older server, or someone who can't see plugins: nothing to count. */
      }
    },
    { immediate: true },
  )

  /** The number to show on each place in the navigation, by its path; 0 shows nothing. */
  const counts = computed<Record<string, number>>(() => ({ '/plugins': plugins.value.setup + plugins.value.broken }))
  return { plugins, counts, apply }
})
