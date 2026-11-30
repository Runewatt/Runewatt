// NFC tags (docs/ui.md, "NFC tags"). A tag holds the address of the app's tag page,
// <origin>/tag/<id>: holding a phone to it opens that page (the installed app on Android, even
// when it's closed), which tells the server, and the server fires tag_scanned for automations'
// tag triggers. Writing a tag, and scanning one while the page is open, use Web NFC: Chrome on
// Android only.
import { useHass } from '@/stores/hass'
import { useNotifications } from '@/stores/notifications'

/** The bits of Web NFC used here (TypeScript's DOM types don't have it). */
interface NdefRecord {
  recordType: string
  data?: DataView
  encoding?: string
}
interface NdefReadingEvent extends Event {
  message: { records: NdefRecord[] }
}
interface NdefReader extends EventTarget {
  scan(options?: { signal?: AbortSignal }): Promise<void>
  write(message: { records: { recordType: string; data: string }[] }, options?: { signal?: AbortSignal; overwrite?: boolean }): Promise<void>
}
type NdefReaderClass = new () => NdefReader

function readerClass(): NdefReaderClass | null {
  if (typeof window === 'undefined') return null
  return ((window as unknown as { NDEFReader?: NdefReaderClass }).NDEFReader) ?? null
}

/** Can this browser write and scan tags itself (Chrome on Android, on a secure page)? */
export function nfcSupported(): boolean {
  return readerClass() !== null && window.isSecureContext
}

/** The address a tag with this id holds: this app's tag page. */
export function tagUrl(id: string): string {
  return new URL(`tag/${encodeURIComponent(id)}`, new URL(import.meta.env.BASE_URL, window.location.origin)).href
}

/**
 * The tag id in a tag's address: Runewatt's (<origin>/tag/<id>) or one Home Assistant's phone
 * apps wrote (https://www.home-assistant.io/tag/<id>). null for anything else.
 */
export function tagIdFrom(address: string): string | null {
  let u: URL
  try {
    u = new URL(address)
  } catch {
    return null
  }
  if (u.protocol !== 'https:' && u.protocol !== 'http:') return null
  const m = /\/tag\/([^/]+)\/?$/.exec(u.pathname)
  if (!m) return null
  try {
    const id = decodeURIComponent(m[1]!).trim()
    return id && id.length <= 128 && !/[\u0000-\u001f\u007f]/.test(id) ? id : null
  } catch {
    return null
  }
}

/** A new tag id: random, as Home Assistant's are. */
export function newTagId(): string {
  if (typeof crypto !== 'undefined' && 'randomUUID' in crypto) return crypto.randomUUID()
  return Array.from({ length: 16 }, () => Math.floor(Math.random() * 256).toString(16).padStart(2, '0')).join('')
}

/** Write a tag with this id. Resolves once a tag was held to the phone and written. */
export async function writeTag(id: string, signal?: AbortSignal): Promise<void> {
  const Reader = readerClass()
  if (!Reader) throw new Error('This browser can’t write NFC tags.')
  await new Reader().write({ records: [{ recordType: 'url', data: tagUrl(id) }] }, { signal })
}

/** Wait for one tag to be held to the phone, and answer its id. */
export function scanTag(signal: AbortSignal): Promise<string> {
  const Reader = readerClass()
  if (!Reader) return Promise.reject(new Error('This browser can’t scan NFC tags.'))
  const reader = new Reader()
  return new Promise<string>((resolve, reject) => {
    signal.addEventListener('abort', () => reject(new DOMException('Stopped', 'AbortError')), { once: true })
    reader.addEventListener('reading', (e) => {
      const ids = (e as NdefReadingEvent).message.records
        .filter((r) => (r.recordType === 'url' || r.recordType === 'absolute-url') && r.data)
        .map((r) => tagIdFrom(new TextDecoder(r.encoding ?? 'utf-8').decode(r.data)))
      const id = ids.find((x): x is string => x !== null)
      if (id) resolve(id)
      else reject(new Error('That tag isn’t one Runewatt or Home Assistant wrote. Write it here first.'))
    })
    reader.addEventListener('readingerror', () => reject(new Error('Couldn’t read that tag. Hold it still against the back of the phone.')))
    reader.scan({ signal }).catch(reject)
  })
}

/** Tell the server a tag was scanned here, saying which device when this one gets notifications. */
export async function reportScan(id: string): Promise<void> {
  const hass = useHass()
  const notes = useNotifications()
  if (!hass.conn) throw new Error('Not connected.')
  await notes.refresh().catch(() => {})
  const device = notes.thisDevice?.id
  try {
    await hass.conn.sendMessagePromise({ type: 'runewatt/tag/scanned', tag_id: id, ...(device ? { device_id: device } : {}) } as never)
  } catch (e) {
    if (/unknown.command/i.test(String((e as Error)?.message ?? e))) throw new Error('This server doesn’t take NFC tags. They need Runewatt’s own server.')
    throw e
  }
}
