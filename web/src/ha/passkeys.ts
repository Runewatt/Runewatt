// Passkeys in the browser (docs/accounts.md): the server sends WebAuthn's options as JSON, with
// binary parts in base64url; the browser wants ArrayBuffers, and its answer goes back as JSON the
// same way. A passkey belongs to the page's host name, so it works only at the address it was
// made at, only over https (or at localhost), and never at an IP address.

const enc = (b: ArrayBuffer | ArrayBufferView): string => {
  const bytes = b instanceof ArrayBuffer ? new Uint8Array(b) : new Uint8Array(b.buffer, b.byteOffset, b.byteLength)
  let s = ''
  for (const x of bytes) s += String.fromCharCode(x)
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

const dec = (s: string): ArrayBuffer => {
  const b = atob(s.replace(/-/g, '+').replace(/_/g, '/').padEnd(Math.ceil(s.length / 4) * 4, '='))
  const out = new Uint8Array(b.length)
  for (let i = 0; i < b.length; i++) out[i] = b.charCodeAt(i)
  return out.buffer
}

export const base64url = { encode: enc, decode: dec }

/** Why passkeys can't be used at this page, in words for the person; null when they can. */
export function passkeyProblem(loc: { protocol: string; hostname: string } | undefined = typeof location !== 'undefined' ? location : undefined): string | null {
  // The address first: browsers hide passkeys entirely from a page that isn't secure, so "this
  // browser doesn't support them" would be wrong there.
  const host = loc?.hostname ?? ''
  if (/^[\d.]+$/.test(host) || host.includes(':') || host.startsWith('['))
    return 'Passkeys don’t work at an IP address: they need Runewatt at a name, over https.'
  const local = host === 'localhost' || host.endsWith('.localhost')
  if (loc?.protocol !== 'https:' && !local) return 'Passkeys need a secure (https) address.'
  if (typeof window === 'undefined' || !('PublicKeyCredential' in window) || !navigator.credentials) return 'This browser doesn’t support passkeys.'
  return null
}

interface OptionsJSON {
  challenge: string
  user?: { id: string; name: string; displayName: string }
  excludeCredentials?: { id: string }[]
  allowCredentials?: { id: string }[]
}

/** `PublicKeyCredentialCreationOptions` from the server's JSON. */
export function creationOptions(o: Record<string, unknown>): PublicKeyCredentialCreationOptions {
  const j = o as unknown as OptionsJSON
  return {
    ...(o as unknown as PublicKeyCredentialCreationOptions),
    challenge: dec(j.challenge),
    user: { ...j.user!, id: dec(j.user!.id) },
    excludeCredentials: (j.excludeCredentials ?? []).map((c) => ({ type: 'public-key', id: dec(c.id) })),
  }
}

/** `PublicKeyCredentialRequestOptions` from the server's JSON. */
export function requestOptions(o: Record<string, unknown>): PublicKeyCredentialRequestOptions {
  const j = o as unknown as OptionsJSON
  return {
    ...(o as unknown as PublicKeyCredentialRequestOptions),
    challenge: dec(j.challenge),
    allowCredentials: (j.allowCredentials ?? []).map((c) => ({ type: 'public-key', id: dec(c.id) })),
  }
}

/** The browser's answer, as JSON for the server. */
export function credentialJSON(c: PublicKeyCredential): Record<string, unknown> {
  const r = c.response as AuthenticatorResponse & Partial<AuthenticatorAttestationResponse & AuthenticatorAssertionResponse>
  const response: Record<string, string> = { clientDataJSON: enc(r.clientDataJSON) }
  if (r.attestationObject) response.attestationObject = enc(r.attestationObject)
  if (r.authenticatorData) response.authenticatorData = enc(r.authenticatorData)
  if (r.signature) response.signature = enc(r.signature)
  if (r.userHandle) response.userHandle = enc(r.userHandle)
  return { id: c.id, rawId: enc(c.rawId), type: c.type, response }
}

/** The person closed the browser's passkey prompt, or it timed out. */
export const canceled = (e: unknown) => e instanceof DOMException && (e.name === 'NotAllowedError' || e.name === 'AbortError')

/** Make a passkey with the server's options. */
export async function createPasskey(options: Record<string, unknown>): Promise<Record<string, unknown>> {
  const c = (await navigator.credentials.create({ publicKey: creationOptions(options) })) as PublicKeyCredential | null
  if (!c) throw new Error('No passkey was made.')
  return credentialJSON(c)
}

/**
 * Use a passkey with the server's options. `conditional` waits for one to be chosen from the
 * username field's autofill (see autofill.ts) instead of opening the browser's prompt.
 */
export async function getPasskey(options: Record<string, unknown>, how: { conditional?: boolean; signal?: AbortSignal } = {}): Promise<Record<string, unknown>> {
  const request: CredentialRequestOptions = { publicKey: requestOptions(options) }
  if (how.conditional) request.mediation = 'conditional'
  if (how.signal) request.signal = how.signal
  const c = (await navigator.credentials.get(request)) as PublicKeyCredential | null
  if (!c) throw new Error('No passkey was chosen.')
  return credentialJSON(c)
}

/** A name for a passkey made on this device: "Chrome on Windows", "Safari on iPhone". */
export function deviceName(ua = typeof navigator !== 'undefined' ? navigator.userAgent : ''): string {
  const browser = /Edg\//.test(ua) ? 'Edge' : /Firefox\//.test(ua) ? 'Firefox' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' : null
  const os = /iPhone/.test(ua)
    ? 'iPhone'
    : /iPad/.test(ua)
      ? 'iPad'
      : /Android/.test(ua)
        ? 'Android'
        : /Mac OS X/.test(ua)
          ? 'Mac'
          : /Windows/.test(ua)
            ? 'Windows'
            : /Linux/.test(ua)
              ? 'Linux'
              : null
  if (browser && os) return `${browser} on ${os}`
  return browser ?? os ?? 'Passkey'
}
