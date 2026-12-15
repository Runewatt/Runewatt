import { describe, expect, it, vi } from 'vitest'
import { computed, nextTick, reactive } from 'vue'

const hass = vi.hoisted(() => ({ value: null as unknown }))
vi.mock('@/stores/hass', () => ({ useHass: () => hass.value }))
import { useTodoList } from './useTodoList'

describe('useTodoList', () => {
  it('keeps one subscription while the list changes, and starts over for another list', async () => {
    const subscribeMessage = vi.fn(async () => async () => {})
    const store = reactive({
      conn: { subscribeMessage },
      entities: { 'todo.a': { state: '1', attributes: { items_revision: '1' } }, 'todo.b': { state: '0', attributes: {} } } as Record<string, { state: string; attributes: Record<string, unknown> }>,
      shown: 'todo.a',
    })
    hass.value = store
    // As the card calls it: the id only while the entity exists, which reads its state.
    const entity = computed(() => store.entities[store.shown])
    useTodoList(() => (entity.value ? store.shown : undefined))
    await nextTick()
    expect(subscribeMessage).toHaveBeenCalledTimes(1)
    for (let n = 2; n < 6; n++) {
      store.entities['todo.a'] = { state: String(n), attributes: { items_revision: String(n) } }
      await nextTick()
    }
    expect(subscribeMessage).toHaveBeenCalledTimes(1)
    store.shown = 'todo.b'
    await nextTick()
    expect(subscribeMessage).toHaveBeenCalledTimes(2)
  })
})
