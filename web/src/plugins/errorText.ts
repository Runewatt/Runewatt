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
