// Notifications that stay in the app until someone dismisses them: Home Assistant's
// persistent_notification, shown from the bell in the navigation. Kept by the server and pushed
// to every app as they change (persistent_notification/subscribe).
import { defineStore } from 'pinia'
import { computed, ref, watch } from 'vue'
import { useHass } from './hass'

export interface PersistentNote {
  notification_id: string
  title?: string | null
  /** Markdown. */
  message: string
  created_at: string
}

interface NotesMessage {
  type: 'current' | 'added' | 'updated' | 'removed'
  notifications: Record<string, PersistentNote>
}

export const usePersistentNotes = defineStore('persistent-notes', () => {
  const hass = useHass()
  const byId = ref<Record<string, PersistentNote>>({})
  const open = ref(false)
  /** Newest first. */
  const list = computed(() => Object.values(byId.value).sort((a, b) => b.created_at.localeCompare(a.created_at)))
  let epoch = 0
  let unsubscribe: (() => void) | undefined

  function apply(m: NotesMessage) {
    if (m.type === 'current') byId.value = { ...m.notifications }
    else if (m.type === 'removed') {
      const next = { ...byId.value }
      for (const id of Object.keys(m.notifications)) delete next[id]
      byId.value = next
    } else byId.value = { ...byId.value, ...m.notifications }
    if (!list.value.length) open.value = false
  }

  watch(
    () => [hass.conn, hass.ready, hass.mode] as const,
    async () => {
      const current = ++epoch
      unsubscribe?.()
      unsubscribe = undefined
      byId.value = {}
      // A share link shows its dashboards and nothing else.
      if (!hass.ready || !hass.conn || hass.mode === 'share') return
      try {
        const stop = await hass.conn.subscribeMessage<NotesMessage>((m) => {
          if (current === epoch) apply(m)
        }, { type: 'persistent_notification/subscribe' })
        if (current !== epoch) stop()
        else unsubscribe = stop
      } catch {
        /* An older server has none to show. */
      }
    },
    { immediate: true },
  )

  async function dismiss(id: string) {
    await hass.callService('persistent_notification', 'dismiss', { notification_id: id })
  }
  async function dismissAll() {
    await hass.callService('persistent_notification', 'dismiss_all', {})
  }
  return { list, open, dismiss, dismissAll }
})
