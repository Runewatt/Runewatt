// How the Network tab shows a host: an icon and a name for what it is, and a short label for
// each thing it advertises. Product and protocol names stay as they are; the generic ones are
// translated.
import { t, type Key } from '@/i18n'
import type { HostKind, HostService, NetworkHost } from './types'

export const KIND_ICON: Record<HostKind, string> = {
  this: 'mdi:server',
  router: 'mdi:router-wireless',
  printer: 'mdi:printer',
  camera: 'mdi:cctv',
  game: 'mdi:gamepad-variant',
  tv: 'mdi:television',
  speaker: 'mdi:speaker',
  media: 'mdi:cast',
  storage: 'mdi:nas',
  hub: 'mdi:hub',
  light: 'mdi:lightbulb',
  smart: 'mdi:chip',
  computer: 'mdi:laptop',
  personal: 'mdi:cellphone',
  unknown: 'mdi:help-network',
}

export const kindLabel = (k: HostKind) => t(`net.k.${k}` as Key)

/** A translated label (`{ key }`), a name that stays as it is, or null to leave it out. */
const MDNS: Record<string, { key: Key } | string | null> = {
  '_airplay._tcp': 'AirPlay',
  '_raop._tcp': 'AirPlay',
  '_googlecast._tcp': 'Chromecast',
  '_spotify-connect._tcp': 'Spotify Connect',
  '_sonos._tcp': 'Sonos',
  '_hap._tcp': 'HomeKit',
  '_hap._udp': 'HomeKit',
  '_homekit._tcp': 'HomeKit',
  '_matter._tcp': 'Matter',
  '_matterc._udp': 'Matter',
  '_meshcop._udp': 'Thread',
  '_trel._udp': 'Thread',
  '_esphomelib._tcp': 'ESPHome',
  '_hue._tcp': 'Hue',
  '_shelly._tcp': 'Shelly',
  '_wled._tcp': 'WLED',
  '_home-assistant._tcp': 'Home Assistant',
  '_mqtt._tcp': 'MQTT',
  '_amzn-wplay._tcp': 'Fire TV',
  '_androidtvremote2._tcp': 'Android TV',
  '_nvstream._tcp': 'GameStream',
  '_ssh._tcp': 'SSH',
  '_sftp-ssh._tcp': 'SFTP',
  '_nfs._tcp': 'NFS',
  '_adisk._tcp': 'Time Machine',
  '_axis-video._tcp': 'Axis',
  '_companion-link._tcp': 'Apple',
  '_apple-mobdev2._tcp': 'Apple',
  '_smb._tcp': { key: 'net.s.files' },
  '_afpovertcp._tcp': { key: 'net.s.files' },
  '_rfb._tcp': { key: 'net.s.screen' },
  '_ipp._tcp': { key: 'net.s.print' },
  '_ipps._tcp': { key: 'net.s.print' },
  '_printer._tcp': { key: 'net.s.print' },
  '_pdl-datastream._tcp': { key: 'net.s.print' },
  '_uscan._tcp': { key: 'net.s.scan' },
  '_scanner._tcp': { key: 'net.s.scan' },
  '_http._tcp': { key: 'net.s.web' },
  '_https._tcp': { key: 'net.s.web' },
  '_device-info._tcp': null,
  '_workstation._tcp': null,
  '_sleep-proxy._udp': null,
}

/** One service's label, or null when it says nothing a person needs (SSDP service types, device info). */
export function serviceLabel(s: HostService): string | null {
  if (s.via === 'mdns') {
    const known = MDNS[s.type]
    if (known === null) return null
    if (typeof known === 'string') return known
    if (known) return t(known.key)
    return s.type.replace(/^_/, '').replace(/\._(tcp|udp)$/, '')
  }
  const st = s.type.toLowerCase()
  if (st.includes(':service:')) return null
  if (st.includes(':mediarenderer:') || st.includes(':mediaserver:')) return 'DLNA'
  if (st.includes(':internetgatewaydevice:') || st.includes(':wandevice:') || st.includes(':wanconnectiondevice:')) return 'UPnP'
  if (st.includes('dial-multiscreen-org')) return 'DIAL'
  if (st.includes(':zoneplayer:')) return 'Sonos'
  if (st.startsWith('roku:')) return 'Roku'
  const m = /:device:([^:]+)/i.exec(s.type)
  return m?.[1] ?? s.type
}

/** A host's labels, each once. */
export function serviceLabels(h: NetworkHost): string[] {
  const out: string[] = []
  for (const s of h.services) {
    const l = serviceLabel(s)
    if (l && !out.includes(l)) out.push(l)
  }
  return out
}

/** What to call a host: its own name, then its host name, then its address. */
export const hostTitle = (h: NetworkHost) => h.name || h.hostname || h.address

/** Numeric order of dotted IPv4 addresses. */
export function byAddress(a: NetworkHost, b: NetworkHost): number {
  const n = (s: string) => s.split('.').reduce((acc, p) => acc * 256 + (Number(p) || 0), 0)
  return n(a.address) - n(b.address)
}
