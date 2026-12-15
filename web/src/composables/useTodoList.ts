import { ref, watch } from 'vue'
import { useHass } from '@/stores/hass'

export interface TodoItem {
  uid: string
  summary: string
  status: 'needs_action' | 'completed'
  due?: string | null
  description?: string
  revision?: string
}

/**
 * A to-do list's items, kept current: subscribed while the list is shown, so a change made on
 * any screen shows here at once. `failed` says the list couldn't be read (the last items stay
 * shown, but nothing should be changed from them); `events` counts the answers, so a caller can
 * tell when the server has shown its own change.
 */
export function useTodoList(entityId: () => string | undefined) {
  const hass = useHass()
  const items = ref<TodoItem[] | null>(null)
  const failed = ref(false)
  const events = ref(0)
  watch(
    // Two sources, compared one by one: one getter giving a new array each time would start
    // over (and read the whole list again) on every change to the list's state.
    [entityId, () => hass.conn] as const,
    ([id, conn], _, cleanup) => {
      items.value = null
      failed.value = false
      if (!id || !conn) return
      let done = false
      let stop: (() => Promise<void>) | undefined
      cleanup(() => {
        done = true
        void stop?.().catch(() => {})
      })
      const accept = (event: { items: TodoItem[] | null }) => {
        if (done) return
        failed.value = !Array.isArray(event.items)
        if (Array.isArray(event.items)) items.value = event.items
        events.value++
      }
      // Sent again after a reconnect, which reads the list afresh.
      conn
        .subscribeMessage<{ items: TodoItem[] | null }>(accept, { type: 'todo/item/subscribe', entity_id: id })
        .then((unsubscribe) => {
          if (done) void unsubscribe().catch(() => {})
          else stop = unsubscribe
        })
        .catch(() => {
          if (!done) failed.value = true
        })
    },
    { immediate: true },
  )
  return { items, failed, events }
}
