import { afterEach, describe, expect, it, vi } from 'vitest'
import { openRadioPage } from './radioPage'

const conn = (answer: () => Promise<unknown>) => ({ sendMessagePromise: vi.fn(answer) }) as unknown as Parameters<typeof openRadioPage>[0] & {
  sendMessagePromise: ReturnType<typeof vi.fn>
}

afterEach(() => vi.restoreAllMocks())

describe('openRadioPage', () => {
  it('opens the tab first, then sends it to the link', async () => {
    const tab = { opener: {} as unknown, location: { href: 'about:blank' }, close: vi.fn() }
    const open = vi.spyOn(window, 'open').mockReturnValue(tab as unknown as Window)
    const c = conn(async () => ({ path: '/api/radios/zigbee/ui/abc/' }))
    expect(await openRadioPage(c, 'zigbee')).toBeNull()
    expect(open).toHaveBeenCalledWith('about:blank', '_blank')
    expect(c.sendMessagePromise).toHaveBeenCalledWith({ type: 'runewatt/radios/zigbee/ui' })
    expect(tab.location.href).toBe('/api/radios/zigbee/ui/abc/')
    expect(tab.opener).toBeNull()
  })

  it('gives the link back when no tab opened, and closes the tab when there is no link', async () => {
    vi.spyOn(window, 'open').mockReturnValue(null)
    expect(await openRadioPage(conn(async () => ({ path: '/api/radios/zwave/ui/x/' })), 'zwave')).toBe('/api/radios/zwave/ui/x/')
    const tab = { opener: {}, location: { href: '' }, close: vi.fn() }
    vi.spyOn(window, 'open').mockReturnValue(tab as unknown as Window)
    await expect(openRadioPage(conn(async () => Promise.reject(new Error("Zigbee2MQTT isn't running"))), 'zigbee')).rejects.toThrow("isn't running")
    expect(tab.close).toHaveBeenCalled()
  })
})
