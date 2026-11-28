// Passkeys in the username field's autofill (WebAuthn conditional mediation): while the sign-in
// page is open, a passkey request waits in the background, and the browser lists this site's
// passkeys under the username field. Choosing one signs in, with no button to find.

/** The browser can list passkeys in autofill. */
export async function autofillAvailable(): Promise<boolean> {
  try {
    const pkc = (globalThis as { PublicKeyCredential?: { isConditionalMediationAvailable?: () => Promise<boolean> } }).PublicKeyCredential
    return !!(await pkc?.isConditionalMediationAvailable?.())
  } catch {
    return false
  }
}

export interface AutofillOptions {
  /** After a round fails: whether to wait for a passkey again. Report the failure here. */
  again(e: unknown): boolean
  /**
   * How long one request waits before it's made again with a new challenge. The server forgets
   * a challenge after 5 minutes, and browsers keep an autofill request open for as long as the
   * page is, so an old one would end in "that passkey didn't work".
   */
  freshFor?: number
  /** The wait between rounds. */
  pause?: number
}

/**
 * Wait for a passkey from autofill, round after round, until `run` signs in, `again` says to
 * stop, or `stop()`. `run` gets the signal that ends its request. A browser that ends each
 * request at once (so there's nothing to wait for) is given up on after three in a row.
 */
export function offerInAutofill(run: (signal: AbortSignal) => Promise<void>, o: AutofillOptions): { stop(): void } {
  const freshFor = o.freshFor ?? 4 * 60_000
  const pause = o.pause ?? 250
  let stopped = false
  let ctl: AbortController | null = null
  let timer: ReturnType<typeof setTimeout> | undefined
  let quick = 0

  async function round() {
    if (stopped) return
    const mine = new AbortController()
    ctl = mine
    let stale = false
    timer = setTimeout(() => {
      stale = true
      mine.abort()
    }, freshFor)
    const began = Date.now()
    try {
      await run(mine.signal)
      stopped = true
      return
    } catch (e) {
      clearTimeout(timer)
      if (stopped) return
      if (!stale) {
        if (!o.again(e)) {
          stopped = true
          return
        }
        quick = Date.now() - began < 1000 ? quick + 1 : 0
        if (quick >= 3) {
          stopped = true
          return
        }
      }
    }
    timer = setTimeout(() => void round(), pause)
  }

  void round()
  return {
    stop() {
      stopped = true
      clearTimeout(timer)
      ctl?.abort()
    },
  }
}
