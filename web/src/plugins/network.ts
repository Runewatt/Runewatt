// How the Network tab shows a host: an icon and a name for what it is, and a short label for
// each thing it advertises. Product and protocol names stay as they are; the generic ones are
// translated.
import { t, type Key } from '@/i18n'
import type { HostKind, HostService, Inspection, NetworkHost } from './types'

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
  '_nut._tcp': 'UPS',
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

/**
 * A brief to paste into an AI agent (in English, as agents read it best): what the device is,
 * what it announces and answers, and the Runewatt tools it can try the device out with.
 */
export function agentBrief(i: Inspection): string {
  const h = i.host
  const facts: [string, string | undefined][] = [
    ['Address', h.address],
    ['Name', h.name],
    ['Hostname', h.hostname],
    ['Model', h.model],
    ['Network card made by', h.maker],
    ['MAC', h.mac && (h.private_mac ? `${h.mac} (made up for privacy)` : h.mac)],
    ['Runewatt guesses it is', h.kind],
    ['Web page', h.page],
    ['Console', h.console && [h.console.model, h.console.state === 'standby' ? 'in rest mode' : 'on', h.console.playing && `playing ${h.console.playing}`, h.console.version && `system ${h.console.version}`].filter(Boolean).join(', ')],
    ['Console id', h.console?.id],
  ]
  const lines = [
    '# Help me make this device work with Runewatt',
    '',
    "Runewatt is my home automation server (it speaks Home Assistant's API). I'd like it to control the device below. " +
      'Please work out how it can be talked to on my network (a local web API, a line protocol, UDP), try that with the ' +
      "Runewatt tools listed at the end, and then tell me the best way to support it: a Runewatt plugin that exists, the " +
      'HTTP devices plugin (for a local web API: a JSON description, no code), the protocol a Home Assistant integration ' +
      'uses, or a new Runewatt plugin.',
    '',
    '## The device',
    ...facts.filter(([, v]) => v).map(([k, v]) => `- ${k}: ${v}`),
  ]
  if (h.services.length) {
    lines.push('', '## What it announces')
    for (const s of h.services) {
      const txt = Object.entries(s.txt ?? {}).map(([k, v]) => (v ? `${k}=${v}` : k))
      lines.push(
        `- ${s.via === 'mdns' ? 'mDNS' : 'UPnP'} ${s.type}${s.port ? ` on port ${s.port}` : ''}${s.name ? ` "${s.name}"` : ''}` +
          (txt.length ? ` (TXT: ${txt.join(', ')})` : ''),
      )
    }
  }
  lines.push('', '## Open ports (common ones only)')
  if (!i.ports.length) lines.push('- None of the common ports accepted a connection.')
  for (const p of i.ports) {
    const bits: string[] = []
    if (p.http) {
      bits.push(`${p.http.url} answered HTTP ${p.http.status}`)
      if (p.http.server) bits.push(`server "${p.http.server}"`)
      if (p.http.title) bits.push(`page title "${p.http.title}"`)
      if (p.http.auth) bits.push(`wants a login (${p.http.auth})`)
      if (p.http.location) bits.push(`redirects to ${p.http.location}`)
      if (p.http.content_type) bits.push(p.http.content_type)
    }
    if (p.greeting) bits.push(`greets with "${p.greeting}"`)
    lines.push(`- ${p.port} (usually ${p.usually})${bits.length ? `: ${bits.join(', ')}` : ''}`)
  }
  const a = JSON.stringify(h.address)
  lines.push(
    '',
    '## Runewatt tools you can use',
    "Through Runewatt's MCP server (`/api/mcp`: `read_api` and `run_api` with these operation ids), or its REST API, " +
      'with a token that has the `mcp` and `plugins:manage` scopes:',
    '- `list_network_hosts` (GET /api/runewatt/network): everything the last network scan found',
    `- \`inspect_network_host\` (POST /api/runewatt/network/inspect, body {"address": ${a}}): this report, fresh`,
    `- \`probe_network_host\` (POST /api/runewatt/network/probe): send one request and see the answer, e.g. {"address": ${a}, "kind": "http", "method": "GET", "path": "/"}; ` +
      'kind "tcp" or "udp" takes "port" and "send" (text with \r \n escapes, or hex digits with "hex": true), and "wait_ms" up to 8000',
    '',
    'Probes only reach hosts the last scan listed. Ask me before sending anything that changes settings on the device or could lock me out.',
    '',
    '## If it has a web API',
    "Runewatt's HTTP devices plugin (`dev.runewatt.examples.rest`) turns one into entities without code. Write its Devices " +
      'setting for me: a JSON list of devices, each with a "name", a "url" and "entities". An entity has a "type" (sensor, ' +
      'binary_sensor, switch, button or number) and a "name"; readings take a "get" path and a "value" (a JSON path like ' +
      '`status.temp` or `sensors[0].value`) or a "regex" for text answers; switches take "turn_on" and "turn_off", buttons ' +
      '"press" and numbers "set", each a request like {"method": "POST", "path": "/pump", "body": {"state": "on"}} ({value} ' +
      'is the number being set). Optional: "unit", "device_class", "scale", "precision", "map", "on", "headers". ' +
      'The whole format is in plugins/rest/README.md, and how plugins are written in docs/plugins.md, both in https://github.com/Runewatt/Runewatt.',
  )
  return lines.join('\n')
}

/** What a console is doing, in a few words, or null when it said nothing. */
export function consoleStatus(h: NetworkHost): string | null {
  const c = h.console
  if (!c) return null
  if (c.state === 'standby') return t('net.resting')
  if (c.playing) return t('net.playing', { game: c.playing })
  if (c.in_game) return t('net.in_game')
  if (c.platform === 'steam') return c.locked ? t('net.steam_locked') : t('net.steam_on')
  return t('net.on')
}
