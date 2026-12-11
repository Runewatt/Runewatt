import type { HostKind, NetworkHost } from './types'
import { KIND_ICON } from './network'

export interface DeviceIdentity {
  icon: string
  kind: HostKind
  product?: string
  brandIcon?: string
  /** Original text badges when the bundled packs don't include a licensed brand mark. */
  brandMark?: string
  source: 'model' | 'name' | 'service' | 'kind'
}

type Rule = { match: RegExp; product: string; icon: string; kind: HostKind; brandIcon?: string; brandMark?: string }
const products: Rule[] = [
  { match: /\bawair\b/i, product: 'Awair', icon: 'mdi:air-filter', kind: 'smart', brandMark: 'AW' },
  { match: /\bonkyo\b|\btx[ -]?(?:nr|rz|sr)\d/i, product: 'Onkyo', icon: 'mdi:audio-video', kind: 'media', brandMark: 'ON' },
  { match: /\b(?:ps5|playstation\s*5)\b/i, product: 'PlayStation 5', icon: 'si:playstation5', kind: 'game' },
  { match: /\b(?:ps4|playstation\s*4)\b/i, product: 'PlayStation 4', icon: 'si:playstation4', kind: 'game' },
  { match: /\bsteam[ -]?deck\b/i, product: 'Steam Deck', icon: 'si:steamdeck', kind: 'game' },
  { match: /\bxbox\b/i, product: 'Xbox', icon: 'mdi:microsoft-xbox', kind: 'game' },
  { match: /\bnintendo[ -]?switch\b/i, product: 'Nintendo Switch', icon: 'mdi:nintendo-switch', kind: 'game' },
  { match: /\biphone(?=\d|\b)/i, product: 'iPhone', icon: 'lucide:smartphone', kind: 'personal', brandIcon: 'si:apple' },
  { match: /\bipad(?=\d|\b)/i, product: 'iPad', icon: 'mdi:tablet', kind: 'personal', brandIcon: 'si:apple' },
  { match: /\bmacbook(?:pro|air)?(?=\d|\b)/i, product: 'MacBook', icon: 'lucide:laptop', kind: 'computer', brandIcon: 'si:apple' },
  { match: /\bimac(?=\d|\b)/i, product: 'iMac', icon: 'lucide:monitor', kind: 'computer', brandIcon: 'si:apple' },
  { match: /\bmac[ -]?mini(?=\d|\b)/i, product: 'Mac mini', icon: 'lucide:monitor', kind: 'computer', brandIcon: 'si:apple' },
  { match: /\bapple[ -]?tv(?=\d|\b)/i, product: 'Apple TV', icon: 'mdi:television', kind: 'media', brandIcon: 'si:apple' },
  { match: /\bhomepod(?=\d|\b)/i, product: 'HomePod', icon: 'mdi:speaker', kind: 'speaker', brandIcon: 'si:apple' },
  { match: /\b(?:google[ -]?)?pixel[ -]?\d/i, product: 'Google Pixel', icon: 'lucide:smartphone', kind: 'personal', brandIcon: 'si:google' },
  { match: /\b(?:samsung[ -]?)?galaxy[ -]?(?:s\d|a\d|z[ -]?(?:fold|flip))/i, product: 'Samsung Galaxy', icon: 'lucide:smartphone', kind: 'personal', brandIcon: 'si:samsung' },
  { match: /\bchromecast\b/i, product: 'Chromecast', icon: 'mdi:cast', kind: 'media', brandIcon: 'si:google' },
  { match: /\b(?:hp[ -]?)?(?:laserjet|officejet|deskjet)/i, product: 'HP', icon: 'mdi:printer', kind: 'printer', brandIcon: 'si:hp' },
  { match: /\b(?:epson[ -]?)?(?:ecotank|workforce)\b/i, product: 'Epson', icon: 'mdi:printer', kind: 'printer', brandIcon: 'si:epson' },
  { match: /\bdiskstation\b|\bsynology\s+(?:ds|rs)\d/i, product: 'Synology', icon: 'mdi:nas', kind: 'storage', brandIcon: 'si:synology' },
  { match: /\bsonos[ -]+(?:one|era|play|beam|arc|roam|move|five)\b/i, product: 'Sonos', icon: 'mdi:speaker', kind: 'speaker', brandIcon: 'si:sonos' },
]

// Vendor evidence decorates a type icon; it never establishes a product or device type.
const brands: [RegExp, string][] = [
  [/\bapple\b/i, 'si:apple'], [/\bhp\b|hewlett[ -]packard/i, 'si:hp'],
  [/\bepson\b/i, 'si:epson'], [/\bsamsung\b/i, 'si:samsung'],
  [/\bubiquiti\b|\bunifi\b/i, 'si:ubiquiti'], [/\bsynology\b/i, 'si:synology'],
  [/\bsonos\b/i, 'si:sonos'], [/\bdell\b/i, 'si:dell'], [/\blenovo\b/i, 'si:lenovo'],
  [/\basus\b|asustek/i, 'si:asus'], [/\btp[ -]?link\b/i, 'si:tplink'],
  [/\bshelly\b/i, 'si:shelly'], [/\broku\b/i, 'si:roku'],
]
const modelKeys = new Set(['model', 'md', 'ty', 'product', 'modelname', 'model_name', 'usb_mdl', 'rpmd', 'am'])

/** Presentation hints, not authoritative inventory: only advertised model fields and names.
 * Never match arbitrary TXT values, a running game's title, MAC vendor, or IP address as a model.
 */
export function deviceIdentity(host: NetworkHost): DeviceIdentity {
  if (host.kind === 'this') return { icon: KIND_ICON.this, kind: 'this', source: 'kind' }
  const services = host.services.map(s => s.type.toLowerCase().replace(/\.local\.?$/, ''))
  const apple = services.includes('_companion-link._tcp') || services.includes('_apple-mobdev2._tcp')
  const computer = services.some(s => ['_ssh._tcp', '_rfb._tcp', '_workstation._tcp', '_smb._tcp'].includes(s))
  const models = [host.console?.model, host.model, ...host.services.flatMap(s =>
    Object.entries(s.txt ?? {}).filter(([k]) => modelKeys.has(k.toLowerCase())).map(([, v]) => v),
  )].filter((s): s is string => !!s)
  const brandIcon = brands.find(([pattern]) => models.some(m => pattern.test(m)))?.[1]
    ?? (!host.private_mac ? brands.find(([pattern]) => pattern.test(host.maker ?? ''))?.[1] : undefined)
  const brandMark = !host.private_mac && /\bonkyo\b/i.test(host.maker ?? '') ? 'ON' : undefined
  for (const [source, values] of [
    ['model', models], ['name', [host.name, host.hostname, ...host.services.map(s => s.name)].filter((s): s is string => !!s)],
  ] as const) {
    for (const value of values) {
      const rule = products.find(r => r.match.test(value) && (
        source === 'model' || host.kind === 'unknown' || host.kind === r.kind
          || (apple && !computer && ['computer', 'media'].includes(host.kind) && r.kind === 'personal')
          || (r.product === 'Onkyo' && ['speaker', 'media'].includes(host.kind))
      ))
      if (rule) return { icon: rule.icon, kind: rule.kind, product: rule.product, brandIcon: rule.brandIcon ?? brandIcon, brandMark: rule.brandMark, source }
    }
    // A real console response beats a user-chosen hostname even for an unknown model.
    if (source === 'model' && host.console) {
      const icon = { playstation: 'si:playstation', xbox: 'mdi:microsoft-xbox', steam: 'si:steam' }[host.console.platform]
      return { icon, kind: host.kind, product: host.console.model, source: 'model' }
    }
  }
  if (host.plugins?.some(p => p.split('.').pop() === 'awair') || /\bawair\b/i.test(host.maker ?? '')) {
    return { icon: 'mdi:air-filter', kind: 'smart', product: 'Awair', brandMark: 'AW', source: 'service' }
  }
  if (host.plugins?.some(p => p.split('.').pop() === 'plex') || services.some(s => s.includes('plex')) || /\bplex\b/i.test([host.model, host.name, ...host.services.map(s => s.name)].join(' '))) {
    const kind = ['unknown', 'personal'].includes(host.kind) ? 'media' : host.kind
    return { icon: kind === 'media' ? 'si:plex' : KIND_ICON[kind], kind, product: 'Plex', brandIcon: kind === 'media' ? undefined : 'si:plex', source: 'service' }
  }
  if (services.includes('_apple-mobdev2._tcp')) {
    return { icon: 'lucide:smartphone', kind: 'personal', product: 'Apple mobile device', brandIcon: 'si:apple', source: 'service' }
  }
  if (apple) {
    const kind = host.kind === 'computer' && !computer ? 'unknown' : host.kind
    return { icon: kind === 'unknown' ? 'si:apple' : KIND_ICON[kind], kind, product: 'Apple device', brandIcon: kind === 'unknown' ? undefined : 'si:apple', source: 'service' }
  }
  if (host.services.some(s => /^_(?:ipp|ipps|printer|pdl-datastream)\._tcp(?:\.local\.?)?$/i.test(s.type))) {
    return { icon: 'mdi:printer', kind: 'printer', brandIcon, source: 'service' }
  }
  return { icon: KIND_ICON[host.kind], kind: host.kind, brandIcon, brandMark, source: 'kind' }
}

/** Follow a device through DHCP changes. Never pin an assignment to a reusable IP address. */
export function deviceIconKey(host: NetworkHost): string | null {
  const mac = host.mac?.replace(/[:-]/g, '').toLowerCase()
  if (mac && /^[0-9a-f]{12}$/.test(mac) && mac !== '000000000000' && mac !== 'ffffffffffff') return `mac:${mac}`
  const name = host.hostname?.trim().toLowerCase().replace(/\.$/, '')
  return name && /^[a-z0-9._-]{1,253}$/.test(name) && !/^\d+(?:\.\d+){3}$/.test(name) ? `host:${name}` : null
}
