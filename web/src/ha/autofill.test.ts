import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { autofillAvailable, offerInAutofill } from './autofill'
import { getPasskey } from './passkeys'
import { SignInError } from './signin'

/** A request that waits until its signal ends it, like a browser's autofill request. */
const waiting = (signal: AbortSignal) =>
  new Promise<void>((_, reject) => signal.addEventListener('abort', () => reject(new SignInError('canceled', 'canceled'))))

beforeEach(() => vi.useFakeTimers())
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('passkeys in autofill', () => {
  it('knows when the browser offers them', async () => {
    expect(await autofillAvailable()).toBe(false)
    vi.stubGlobal('PublicKeyCredential', { isConditionalMediationAvailable: async () => true })
    expect(await autofillAvailable()).toBe(true)
    vi.stubGlobal('PublicKeyCredential', { isConditionalMediationAvailable: async () => Promise.reject(new Error('no')) })
    expect(await autofillAvailable()).toBe(false)
  })

  it('asks the browser to wait for one from the username field', async () => {
    const get = vi.fn(async () => null)
    vi.stubGlobal('navigator', { ...navigator, credentials: { get } })
    const signal = new AbortController().signal
    await expect(getPasskey({ challenge: 'AQ' }, { conditional: true, signal })).rejects.toThrow(/No passkey/)
    expect(get).toHaveBeenCalledWith(expect.objectContaining({ mediation: 'conditional', signal }))
  })

  it('waits round after round with a fresh challenge, until stopped', async () => {
    const run = vi.fn(waiting)
    const again = vi.fn(() => true)
    const offer = offerInAutofill(run, { again, freshFor: 1000, pause: 10 })
    expect(run).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(1010)
    expect(run).toHaveBeenCalledTimes(2) // a stale request isn't a failure
    expect(again).not.toHaveBeenCalled()
    offer.stop()
    expect(run.mock.calls[1]![0].aborted).toBe(true)
    await vi.advanceTimersByTimeAsync(5000)
    expect(run).toHaveBeenCalledTimes(2)
  })

  it('stops once signed in, or when told to', async () => {
    const signedIn = vi.fn(async () => {})
    offerInAutofill(signedIn, { again: () => true, pause: 10 })
    await vi.advanceTimersByTimeAsync(100)
    expect(signedIn).toHaveBeenCalledTimes(1)

    const refused = vi.fn(async () => Promise.reject(new SignInError('no passkeys here', 'other')))
    const again = vi.fn(() => false)
    offerInAutofill(refused, { again, pause: 10 })
    await vi.advanceTimersByTimeAsync(100)
    expect(refused).toHaveBeenCalledTimes(1)
    expect(again).toHaveBeenCalledWith(expect.objectContaining({ reason: 'other' }))
  })

  it('gives up on a browser that ends every request at once', async () => {
    const run = vi.fn(async () => Promise.reject(new SignInError('canceled', 'canceled')))
    offerInAutofill(run, { again: () => true, pause: 10 })
    await vi.advanceTimersByTimeAsync(1000)
    expect(run).toHaveBeenCalledTimes(3)
  })
})
