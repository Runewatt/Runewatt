import { afterEach, describe, expect, it, vi } from 'vitest'
import { base64url, creationOptions, credentialJSON, deviceName, passkeyProblem, requestOptions } from './passkeys'

const bytes = (b: ArrayBuffer) => [...new Uint8Array(b)]

afterEach(() => vi.unstubAllGlobals())

describe('passkeys in the browser', () => {
  it('turns base64url into bytes and back, without padding', () => {
    const b = new Uint8Array([0, 1, 250, 251, 252, 253, 254, 255]).buffer
    const s = base64url.encode(b)
    expect(s).toBe('AAH6-_z9_v8')
    expect(bytes(base64url.decode(s))).toEqual(bytes(b))
    expect(bytes(base64url.decode('AAH6-_z9_v8='))).toEqual(bytes(b))
  })

  it('turns the server’s options into what the browser wants', () => {
    const c = creationOptions({
      challenge: 'AQID',
      rp: { id: 'home.example', name: 'Runewatt' },
      user: { id: 'dTE', name: 'sam', displayName: 'Sam' },
      pubKeyCredParams: [{ type: 'public-key', alg: -7 }],
      excludeCredentials: [{ type: 'public-key', id: 'BAU' }],
    })
    expect(bytes(c.challenge as ArrayBuffer)).toEqual([1, 2, 3])
    expect(new TextDecoder().decode(c.user.id as ArrayBuffer)).toBe('u1')
    expect(bytes(c.excludeCredentials![0]!.id as ArrayBuffer)).toEqual([4, 5])
    expect(c.rp.id).toBe('home.example')
    const r = requestOptions({ challenge: 'AQID', rpId: 'home.example', allowCredentials: [] })
    expect(bytes(r.challenge as ArrayBuffer)).toEqual([1, 2, 3])
    expect(r.rpId).toBe('home.example')
  })

  it('sends the browser’s answer back as JSON', () => {
    const buf = (...b: number[]) => new Uint8Array(b).buffer
    const j = credentialJSON({
      id: 'AQ',
      rawId: buf(1),
      type: 'public-key',
      response: { clientDataJSON: buf(2), authenticatorData: buf(3), signature: buf(4), userHandle: buf(5) },
    } as unknown as PublicKeyCredential)
    expect(j).toEqual({ id: 'AQ', rawId: 'AQ', type: 'public-key', response: { clientDataJSON: 'Ag', authenticatorData: 'Aw', signature: 'BA', userHandle: 'BQ' } })
  })

  it('says why a page can’t use passkeys', () => {
    // An insecure page hides passkeys from it: the address is the reason, not the browser.
    expect(passkeyProblem({ protocol: 'http:', hostname: '192.168.1.20' })).toContain('IP address')
    expect(passkeyProblem({ protocol: 'http:', hostname: 'runewatt.local' })).toContain('https')
    expect(passkeyProblem({ protocol: 'https:', hostname: 'home.example' })).toContain('doesn’t support')
    vi.stubGlobal('PublicKeyCredential', class {})
    vi.stubGlobal('navigator', { ...navigator, credentials: {} })
    expect(passkeyProblem({ protocol: 'https:', hostname: 'home.tail1234.ts.net' })).toBeNull()
    expect(passkeyProblem({ protocol: 'http:', hostname: 'localhost' })).toBeNull()
    expect(passkeyProblem({ protocol: 'http:', hostname: 'runewatt.local' })).toContain('https')
    expect(passkeyProblem({ protocol: 'https:', hostname: '192.168.1.20' })).toContain('IP address')
    expect(passkeyProblem({ protocol: 'http:', hostname: '[::1]' })).toContain('IP address')
  })

  it('names a passkey after the device it was made on', () => {
    expect(deviceName('Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1')).toBe('Safari on iPhone')
    expect(deviceName('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Edg/131.0')).toBe('Edge on Windows')
    expect(deviceName('')).toBe('Passkey')
  })
})
