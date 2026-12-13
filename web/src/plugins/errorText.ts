/**
 * A plugin's last error as a sentence: the host's layers ("init failed: unavailable: request
 * failed: …") come off the front, leaving what went wrong. With `capital`, a leading plain word
 * gets a capital letter (an address like `api.example.com` is left as it is).
 */
const LAYERS = ['init failed:', 'unavailable:', 'request failed:', 'internal error:']

export function errorText(raw: string, capital = false): string {
  let s = raw.trim()
  for (let changed = true; changed; ) {
    changed = false
    for (const l of LAYERS) {
      if (s.toLowerCase().startsWith(l) && s.length > l.length) {
        s = s.slice(l.length).trimStart()
        changed = true
      }
    }
  }
  const first = s.split(/[\s:]/, 1)[0] ?? ''
  return capital && /^[a-z]+$/.test(first) ? s.charAt(0).toUpperCase() + s.slice(1) : s
}

const NOT_SET_UP = 'not set up yet:'

/** The settings a "not set up yet" error says are missing (`"host" is a required property`), by key. */
export function missingSettings(raw: string): string[] {
  return [...new Set([...raw.matchAll(/"([^"\n]{1,80})" is a required property/g)].map((m) => m[1]!))]
}

/** What a plugin said it needs before it can start, after "not set up yet:", as a sentence; or null. */
export function setupNote(raw: string): string | null {
  const at = raw.toLowerCase().lastIndexOf(NOT_SET_UP)
  if (at < 0) return null
  const rest = raw.slice(at + NOT_SET_UP.length).trim()
  if (!rest || missingSettings(rest).length) return null
  const s = rest.charAt(0).toUpperCase() + rest.slice(1)
  return /[.!?]$/.test(s) ? s : `${s}.`
}
