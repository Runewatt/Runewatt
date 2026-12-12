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
