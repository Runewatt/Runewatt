// Setup links from a plugin's signed manifest (docs/plugin-setup.md), made safe to show.
//
// A fixed link is an https address; the server checked when the package was installed that
// its host belongs to a provider the plugin already talks to. A link may instead have
// `{config.<field>}` as its whole host, filled here from the plugin's settings as they stand
// in its form, saved or just typed. The value must be a plain host name or IP address, with
// an optional port, and nothing else, so a setting can't add a path, credentials or another
// scheme. Until it is, the link shows disabled. Links are only ever followed when someone
// clicks or scans them.
import type { ConfigSecrets, SetupLink } from './types'

export interface ShownLink {
  title: string
  /** The address to open, or null while the setting it needs isn't entered yet. */
  href: string | null
  /** The destination host (with any port), shown next to the button. */
  host: string
  /** The setting to enter first, when `href` is null. */
  needs?: string
  qr: boolean
}

const LABEL = '[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?'
const HOST_NAME = new RegExp(`^(?=.{1,253}$)${LABEL}(?:\\.${LABEL})*$`)
const IPV6 = /^\[[0-9A-Fa-f:.]{2,45}\]$/

/** `value` as a link's host if it is a plain host name or IP address with an optional port. */
export function plainHost(value: unknown): string | null {
  if (typeof value !== 'string') return null
  const v = value.trim()
  if (!v || v.length > 260) return null
  const m = /^(.*?)(?::(\d{1,5}))?$/.exec(v)
  const host = m?.[1] ?? ''
  const port = m?.[2]
  if (port !== undefined && (Number(port) < 1 || Number(port) > 65535)) return null
  if (!HOST_NAME.test(host) && !IPV6.test(host)) return null
  return v
}

const PLACEHOLDER = /^(https?):\/\/\{config\.([A-Za-z0-9_]{1,64})\}([/?#][\x21-\x7e]*)?$/

/** An https address without credentials or braces, as the server allows a fixed link. */
function fixedLink(url: string): URL | null {
  if (url.length > 512 || !/^[\x21-\x7e]+$/.test(url) || /[{}]/.test(url)) return null
  try {
    const u = new URL(url)
    return u.protocol === 'https:' && u.hostname && !u.username && !u.password && !u.port ? u : null
  } catch { return null }
}

/**
 * A setup link as it shows: the address to open with `config` filled in, or disabled with the
 * setting to enter first. Null for a link that isn't safe to show at all (the server refuses
 * those, so this only guards against an older or altered listing). `secrets` are the settings
 * the server keeps hidden; they never fill a link.
 */
export function showLink(link: SetupLink, config: Record<string, unknown> | undefined, secrets?: ConfigSecrets, title?: (field: string) => string): ShownLink | null {
  if (typeof link?.title !== 'string' || !link.title.trim() || link.title.length > 80 || typeof link.url !== 'string') return null
  const qr = link.qr === true
  const m = PLACEHOLDER.exec(link.url)
  if (!m) {
    const u = fixedLink(link.url)
    return u && { title: link.title, href: u.href, host: u.host, qr }
  }
  const [, scheme, field, tail = ''] = m as unknown as [string, string, string, string?]
  if (secrets && field in secrets) return null
  const disabled = { title: link.title, href: null, host: '', needs: title?.(field) ?? field, qr }
  const host = plainHost(config?.[field])
  if (!host) return disabled
  try {
    const u = new URL(`${scheme}://${host}${tail}`)
    // The address must name exactly the host that was entered: no rewritten numbers, and a
    // port that is the scheme's default is the only thing that may drop out.
    const entered = host.toLowerCase()
    const same = u.host === entered || (u.port === '' && entered === `${u.hostname}:${scheme === 'https' ? 443 : 80}`)
    if (u.protocol !== `${scheme}:` || u.username || u.password || !same) return disabled
    return { title: link.title, href: u.href, host: u.host, qr }
  } catch { return disabled }
}
