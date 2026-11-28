import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { offerPasskey } from './passkeyOffer'
import { useHass } from './hass'
import { useToasts } from './toasts'

const buf = (...b: number[]) => new Uint8Array(b).buffer

/** A localStorage that keeps what it's given. */
function fakeStorage(): Storage {
  const m = new Map<string, string>()
  return {
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
    clear: () => m.clear(),
    key: (i: number) => [...m.keys()][i] ?? null,
    get length() {
      return m.size
    },
  }
}

/** A pretend server that keeps passkeys, holding `kept` already. */
function server(kept: Record<string, unknown>[] = []) {
  const sent: Record<string, unknown>[] = []
  useHass().conn = {
    async sendMessagePromise(msg: Record<string, unknown>) {
      sent.push(msg)
      switch (msg.type) {
        case 'runewatt/passkeys/list':
          return kept.map((k) => ({ ...k }))
        case 'runewatt/passkeys/add/start':
          return { challenge: 'AQID', rp: { id: 'localhost', name: 'Runewatt' }, user: { id: 'dTE', name: 'sam', displayName: 'Sam' }, pubKeyCredParams: [] }
        case 'runewatt/passkeys/add/finish':
          kept.push({ id: 'AQ', name: msg.name, rp_id: 'localhost', created_at: '2026-11-28T12:00:00Z', last_used_at: null })
          return kept.at(-1)
      }
      throw new Error(`unexpected ${String(msg.type)}`)
    },
  } as never
  return sent
}

beforeEach(() => {
  setActivePinia(createPinia())
  vi.stubGlobal('localStorage', fakeStorage())
  vi.stubGlobal('PublicKeyCredential', class {})
  const create = vi.fn(async () => ({ id: 'AQ', rawId: buf(1), type: 'public-key', response: { clientDataJSON: buf(2), attestationObject: buf(3) } }))
  vi.stubGlobal('navigator', { ...navigator, userAgent: 'Mozilla/5.0 (X11; Linux x86_64) Chrome/140.0', credentials: { create } })
})
afterEach(() => vi.unstubAllGlobals())

describe('offering a passkey after a password sign-in', () => {
  it('offers once on this device, and saves one when asked', async () => {
    const sent = server()
    expect(await offerPasskey('localhost')).toBe(true)
    const toast = useToasts().items.at(-1)!
    expect(toast.message).toMatch(/passkey/)
    expect(toast.action?.label).toBe('Save a passkey')

    toast.action!.run()
    await vi.waitFor(() => expect(useToasts().items.at(-1)?.message).toMatch(/Passkey saved/))
    expect(sent.find((m) => m.type === 'runewatt/passkeys/add/finish')).toMatchObject({ name: 'Chrome on Linux' })

    // Never again on this device, even if the passkey goes.
    expect(await offerPasskey('localhost')).toBe(false)
  })

  it('doesn’t offer when the account has a passkey for this address', async () => {
    server([{ id: 'x', name: 'Phone', rp_id: 'localhost', created_at: '', last_used_at: null }])
    expect(await offerPasskey('localhost')).toBe(false)
    expect(useToasts().items).toEqual([])
  })

  it('doesn’t offer where passkeys can’t work, or the server has none', async () => {
    server()
    vi.stubGlobal('PublicKeyCredential', undefined)
    vi.stubGlobal('navigator', { ...navigator, credentials: undefined })
    expect(await offerPasskey('localhost')).toBe(false)
    vi.stubGlobal('PublicKeyCredential', class {})
    vi.stubGlobal('navigator', { ...navigator, credentials: {} })
    useHass().conn = { sendMessagePromise: async () => Promise.reject(new Error('Unknown command')) } as never
    expect(await offerPasskey('localhost')).toBe(false)
    expect(localStorage.length).toBe(0)
  })
})
