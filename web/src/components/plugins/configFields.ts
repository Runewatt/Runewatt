import type { JsonSchema } from '@/plugins/types'

// How a settings form lays out a plugin's config schema: in the order the plugin declares, with
// tuning settings (poll intervals, timeouts) in a collapsed "Advanced" group, and a readable
// label for a setting the plugin left untitled.

/**
 * The setting keys in the order to show them. Older `rwp` releases packed manifests with their
 * keys sorted, which lost the declared order; keys in alphabetical order are taken to be that,
 * and ranked instead: required first, then who and where (account, address), then
 * passwords, then tokens and keys, then the rest, tuning last.
 */
export function orderedKeys(schema: JsonSchema): string[] {
  const keys = Object.keys(schema.properties ?? {})
  if (keys.length < 3 || !keys.every((k, i) => i === 0 || keys[i - 1]! <= k)) return keys
  const required = new Set(schema.required ?? [])
  const rank = (k: string) => (required.has(k) ? 0 : 10) + group(k, schema.properties![k]!)
  return keys.map((k, i) => ({ k, i, r: rank(k) })).sort((a, b) => a.r - b.r || a.i - b.i).map((x) => x.k)
}

function group(key: string, p: JsonSchema): number {
  const k = key.toLowerCase()
  if (/(^|_)(account|e?mail|user(name)?|login|host|hosts|address|url|server|ip)$/.test(k)) return 0
  if (p.format === 'password' || /(^|_)(password|passcode|secret)$/.test(k)) return 1
  if (/(^|_)(token|key|api_key|pin|code|client_id|client_secret)$/.test(k)) return 2
  if (isTuning(key, p)) return 4
  return 3
}

const TUNING = /(^|_)(poll|polling|refresh|rescan|scan|interval|timeout|retry|retries|tick|keepalive|check)(_|$)|_(seconds|secs|minutes|mins|ms|millis)$/

/** A number that tunes how often or how long, with a default: poll intervals, timeouts, retries. */
function isTuning(key: string, p: JsonSchema): boolean {
  return (p.type === 'integer' || p.type === 'number') && p.default !== undefined && TUNING.test(key.toLowerCase())
}

/**
 * Whether a setting belongs under "Advanced": `x-advanced` when the plugin says, otherwise an
 * optional tuning number.
 */
export function isAdvanced(key: string, p: JsonSchema, required: boolean): boolean {
  if (typeof p['x-advanced'] === 'boolean') return p['x-advanced'] && !required
  return !required && isTuning(key, p)
}

const UPPER = new Set(['api', 'id', 'url', 'uri', 'ip', 'mac', 'tls', 'ssl', 'http', 'https', 'mqtt', 'dns', 'uuid', 'pin', 'tcp', 'udp', 'ssh', 'sn', 'rtsp', 'ha', 'ws'])
const UNITS: Record<string, string> = { seconds: 'seconds', secs: 'seconds', s: 'seconds', minutes: 'minutes', mins: 'minutes', ms: 'milliseconds', millis: 'milliseconds', hours: 'hours' }
const EVERY = new Set(['poll', 'polling', 'refresh', 'rescan', 'scan', 'check', 'update'])

/**
 * A label for a setting the plugin left untitled, made from its key: `poll_seconds` is "Poll
 * every (seconds)", `api_key` is "API key". English, like the keys it is made from; `unit`
 * names a unit in the reader's language.
 */
export function humanize(key: string, unit: (u: string) => string = (u) => u): string {
  const words = key
    .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
    .split(/[_\-.\s]+/)
    .filter(Boolean)
    .map((w) => w.toLowerCase())
  if (!words.length) return key
  let suffix = ''
  const last = words[words.length - 1]!
  const named = UNITS[last]
  if (words.length > 1 && named) {
    words.pop()
    suffix = ` (${unit(named)})`
    if (words.length === 1 && EVERY.has(words[0]!)) words.push('every')
  }
  const text = words.map((w) => (UPPER.has(w) ? w.toUpperCase() : w)).join(' ')
  return text.charAt(0).toUpperCase() + text.slice(1) + suffix
}
