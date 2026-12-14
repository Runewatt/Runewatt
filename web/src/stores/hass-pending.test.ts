import { afterEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { useHass } from './hass'

afterEach(() => vi.restoreAllMocks())

describe('a service call on its way', () => {
  it('marks the entity pending from the call until the answer, and after a failure too', async () => {
    setActivePinia(createPinia())
    const hass = useHass()
    await hass.connectDemo()
    const id = Object.keys(hass.entities).find((e) => e.startsWith('lock.'))!
    let answer!: () => void
    let fail!: (e: Error) => void
    const call = vi.spyOn(hass.conn!, 'callService')
    call.mockImplementationOnce(() => new Promise<never>((resolve) => (answer = () => resolve(undefined as never))))
    const done = hass.callService('lock', 'unlock', undefined, { entity_id: id })
    expect(hass.pending(id)).toBe(true)
    answer()
    await done
    expect(hass.pending(id)).toBe(false)

    call.mockImplementationOnce(() => new Promise<never>((_, reject) => (fail = reject)))
    const failed = hass.callService('lock', 'lock', { entity_id: id }, undefined, { quiet: true })
    expect(hass.pending(id)).toBe(true)
    fail(new Error('no'))
    await expect(failed).rejects.toThrow('no')
    expect(hass.pending(id)).toBe(false)
  })

  it('leaves a call with an optimistic state to show that state instead', async () => {
    setActivePinia(createPinia())
    const hass = useHass()
    await hass.connectDemo()
    const id = Object.keys(hass.entities).find((e) => e.startsWith('switch.'))!
    let answer!: () => void
    vi.spyOn(hass.conn!, 'callService').mockImplementationOnce(() => new Promise<never>((resolve) => (answer = () => resolve(undefined as never))))
    const done = hass.callService('switch', 'turn_on', undefined, { entity_id: id }, { optimistic: { entity_id: id, state: 'on' } })
    expect(hass.pending(id)).toBe(false)
    expect(hass.entities[id]!.state).toBe('on')
    answer()
    await done
  })
})
