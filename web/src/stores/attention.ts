// Counts of what needs the owner's attention, shown as a number on the navigation's places:
// for Plugins, plugins waiting to be set up, plugins that stopped working and updates held for
// the owner's OK (less those put off with Not now). The server pushes them now and whenever they
// change (runewatt/plugins/attention).
import { defineStore } from 'pinia'
import { computed, ref, watch } from 'vue'
import { useHass } from './hass'
import { usePluginUpdates } from './pluginUpdates'
import type { Attention, HeldRelease } from '@/generated/plugin-replies'

/** As the server sends it; older servers leave out `updates`. */
export type AttentionMessage = { plugins?: Partial<Attention['plugins']> }

export const useAttention = defineStore('attention', () => {
  const hass = useHass()
  const later = usePluginUpdates()
  const plugins = ref({ setup: 0, broken: 0 })
  /** Updates held for the owner's OK (newer servers). */
  const updates = ref<HeldRelease[]>([])
  let epoch = 0
  let unsubscribe: (() => void) | undefined

  function apply(m: AttentionMessage) {
    plugins.value = { setup: Math.max(0, m.plugins?.setup ?? 0), broken: Math.max(0, m.plugins?.broken ?? 0) }
    const held = m.plugins?.updates
    updates.value = Array.isArray(held) ? held.filter((u) => typeof u?.id === 'string' && typeof u.version === 'string') : []
  }

  watch(
    () => [hass.conn, hass.ready, hass.mode] as const,
    async () => {
      const current = ++epoch
      unsubscribe?.()
      unsubscribe = undefined
      plugins.value = { setup: 0, broken: 0 }
      updates.value = []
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

  /** Held updates the owner hasn't put off. */
  const updatesToReview = computed(() => updates.value.filter((u) => !later.putOffNow(u.id, u.version)))

  /** The number to show on each place in the navigation, by its path; 0 shows nothing. */
  const counts = computed<Record<string, number>>(() => ({ '/plugins': plugins.value.setup + plugins.value.broken + updatesToReview.value.length }))
  return { plugins, updates, updatesToReview, counts, apply }
})
