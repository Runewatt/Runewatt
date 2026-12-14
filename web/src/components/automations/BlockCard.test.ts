import { afterEach, expect, it } from 'vitest'
import { createApp, h, nextTick, ref, type App } from 'vue'
import { createPinia } from 'pinia'
import type { Block } from '@/automations/types'
import BlockCard from './BlockCard.vue'

let app: App | undefined
afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = '' })

function mount(initial: Block) {
  const block = ref(initial)
  const el = document.createElement('div'); document.body.appendChild(el)
  app = createApp({ render: () => h(BlockCard, {
    section: 'triggers', block: block.value, index: 0, count: 1, problems: [], name: (id: string) => id,
    startOpen: true, onUpdate: (value: Block) => { block.value = value },
  }) }).use(createPinia())
  app.mount(el)
  return { block, el }
}

it('shows the default MQTT QoS and stores changes as numbers while preserving the trigger', async () => {
  const { block, el } = mount({ trigger: 'mqtt', topic: 'home/+/button', payload: '', id: 'remote' })
  const select = el.querySelector<HTMLSelectElement>('select[aria-label="Delivery quality (QoS)"]')!
  expect(select.value).toBe('0')
  expect(block.value.qos).toBeUndefined()
  for (const qos of [2, 1, 0]) {
    select.value = String(qos); select.dispatchEvent(new Event('change')); await nextTick()
    expect(block.value).toEqual({ trigger: 'mqtt', topic: 'home/+/button', payload: '', id: 'remote', qos })
  }
  expect(el.textContent).toContain('broker may grant a lower level')
})

it('keeps an imported MQTT level selected', () => {
  const { el } = mount({ trigger: 'mqtt', topic: 'home/#', qos: 2 })
  expect(el.querySelector<HTMLSelectElement>('select[aria-label="Delivery quality (QoS)"]')!.value).toBe('2')
})

it('edits a time trigger’s times, including one held by a helper', async () => {
  const { block, el } = mount({ trigger: 'time', at: '07:00:00' })
  const time = el.querySelector<HTMLInputElement>('[data-testid="time-at-time"]')!
  expect(time.value).toBe('07:00')
  time.value = '06:15'; time.dispatchEvent(new Event('change')); await nextTick()
  expect(block.value.at).toBe('06:15:00')
  el.querySelector<HTMLButtonElement>('[data-testid="time-at-add"]')!.click(); await nextTick()
  expect(block.value.at).toEqual(['06:15:00', '07:00:00'])
  const kind = el.querySelectorAll<HTMLSelectElement>('[data-testid="time-at-kind"]')[1]!
  kind.value = 'entity'; kind.dispatchEvent(new Event('change')); await nextTick()
  expect(block.value.at).toEqual(['06:15:00', ''])
  // An automation that names one keeps it, and an offset moves it.
  block.value = { trigger: 'time', at: ['06:15:00', 'input_datetime.wake'] }; await nextTick()
  expect(el.querySelector<HTMLSelectElement>('[data-testid="time-at-entity"]')!.value).toBe('input_datetime.wake')
  const offset = el.querySelector<HTMLInputElement>('[data-testid="time-at-offset"]')!
  offset.value = '-00:10:00'; offset.dispatchEvent(new Event('change')); await nextTick()
  expect(block.value.at).toEqual(['06:15:00', { entity_id: 'input_datetime.wake', offset: '-00:10:00' }])
  el.querySelector<HTMLButtonElement>('button[aria-label="Remove time 1"]')!.click(); await nextTick()
  expect(block.value.at).toEqual({ entity_id: 'input_datetime.wake', offset: '-00:10:00' })
})
