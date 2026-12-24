// Demo mode's network: what a scan of a typical home finds, so the Network tab has something to
// show and search. Addresses match the demo's found plugins (the Hue Bridge at .20, the NAS at .5).
import type { Inspection, NetworkHost, NetworkView, OpenPort } from './types'
import { noFacts, type NetworkFacts } from './networkMap'

const HOSTS: NetworkHost[] = [
  {
    address: '192.168.1.1', mac: '74:ac:b9:12:34:01', maker: 'Ubiquiti', name: 'UniFi Dream Router', hostname: 'unifi.local', model: 'UDR',
    kind: 'router', page: 'https://192.168.1.1/',
    services: [{ via: 'ssdp', type: 'urn:schemas-upnp-org:device:InternetGatewayDevice:1' }, { via: 'mdns', type: '_https._tcp', name: 'UniFi Dream Router', port: 443 }],
  },
  {
    address: '192.168.1.2', mac: 'dc:a6:32:5e:00:12', maker: 'Raspberry Pi', name: 'Runewatt', hostname: 'runewatt.local', kind: 'this',
    services: [{ via: 'mdns', type: '_home-assistant._tcp', name: 'Runewatt', port: 8123 }],
  },
  {
    address: '192.168.1.3', mac: '74:ac:b9:12:34:03', maker: 'Ubiquiti', name: 'Office switch', model: 'USW Lite 8 PoE', kind: 'router', services: [],
  },
  {
    address: '192.168.1.6', mac: '74:ac:b9:12:34:06', maker: 'Ubiquiti', name: 'Downstairs access point', model: 'U6 Pro', kind: 'router', services: [],
  },
  {
    address: '192.168.1.7', mac: '74:ac:b9:12:34:07', maker: 'Ubiquiti', name: 'Upstairs access point', model: 'U6 Lite', kind: 'router', services: [],
  },
  {
    address: '192.168.1.5', mac: '00:11:32:aa:bb:05', maker: 'Synology', name: 'nas', hostname: 'nas.local', model: 'DS923+', kind: 'storage',
    page: 'http://192.168.1.5:5000/', plugins: ['everything_bridge'],
    services: [
      { via: 'mdns', type: '_smb._tcp', name: 'nas', port: 445 },
      { via: 'mdns', type: '_adisk._tcp', name: 'nas', port: 9 },
      { via: 'mdns', type: '_nut._tcp', name: 'APC Back-UPS 1500', port: 3493 },
      { via: 'mdns', type: '_mqtt._tcp', name: 'Mosquitto on nas', port: 1883 },
      { via: 'mdns', type: '_http._tcp', name: 'nas', port: 5000 },
    ],
  },
  {
    address: '192.168.1.20', mac: 'ec:b5:fa:1a:2b:3c', maker: 'Signify', name: 'Hue Bridge - 1A2B3C', hostname: 'ecb5fa1a2b3c.local', model: 'BSB002',
    kind: 'hub', page: 'http://192.168.1.20/', plugins: ['hue'],
    services: [{ via: 'mdns', type: '_hue._tcp', name: 'Hue Bridge - 1A2B3C', port: 443, txt: { bridgeid: 'ecb5fafffe1a2b3c', modelid: 'BSB002' } }, { via: 'mdns', type: '_hap._tcp', name: 'Hue Bridge - 1A2B3C', port: 8080 }],
  },
  {
    address: '192.168.1.31', mac: '64:95:6c:44:31:aa', maker: 'LG Electronics', name: 'Living room TV', hostname: 'lgwebostv.local', model: 'OLED65C3',
    kind: 'tv',
    services: [
      { via: 'mdns', type: '_airplay._tcp', name: 'Living room TV', port: 7000 },
      { via: 'mdns', type: '_hap._tcp', name: 'Living room TV', port: 52157 },
      { via: 'ssdp', type: 'urn:dial-multiscreen-org:device:dial:1' },
      { via: 'ssdp', type: 'urn:schemas-upnp-org:device:MediaRenderer:1' },
    ],
  },
  {
    address: '192.168.1.32', mac: '34:7e:5c:20:32:bb', maker: 'Sonos', name: 'Living Room', hostname: 'sonos347e5c2032bb.local', model: 'Sonos Arc',
    kind: 'speaker',
    services: [{ via: 'mdns', type: '_sonos._tcp', name: 'Living Room', port: 1443 }, { via: 'mdns', type: '_airplay._tcp', name: 'Living Room', port: 7000 }, { via: 'mdns', type: '_spotify-connect._tcp', name: 'Living Room', port: 1400 }],
  },
  {
    address: '192.168.1.33', mac: 'f4:f5:d8:55:33:cc', maker: 'Google', name: 'Kitchen display', hostname: 'kitchen-display.local', model: 'Google Nest Hub',
    kind: 'media',
    services: [{ via: 'mdns', type: '_googlecast._tcp', name: 'Kitchen display', port: 8009, txt: { md: 'Google Nest Hub', fn: 'Kitchen display' } }],
  },
  {
    address: '192.168.1.40', mac: 'a0:b1:c2:d3:e4:f5', maker: 'HP', name: 'HP OfficeJet Pro 9010 [D3E4F5]', hostname: 'HPD3E4F5.local', model: 'HP OfficeJet Pro 9010 series',
    kind: 'printer', page: 'http://192.168.1.40/',
    services: [
      { via: 'mdns', type: '_ipp._tcp', name: 'HP OfficeJet Pro 9010 [D3E4F5]', port: 631, txt: { rp: 'ipp/print', ty: 'HP OfficeJet Pro 9010 series' } },
      { via: 'mdns', type: '_uscan._tcp', name: 'HP OfficeJet Pro 9010 [D3E4F5]', port: 8080 },
      { via: 'mdns', type: '_http._tcp', name: 'HP OfficeJet Pro 9010 [D3E4F5]', port: 80 },
    ],
  },
  {
    address: '192.168.1.50', mac: '00:d9:d1:7a:50:01', maker: 'Sony Interactive Entertainment', name: 'PS5-Living', model: 'PS5', kind: 'game',
    console: { address: '192.168.1.50', platform: 'playstation', model: 'PS5', name: 'PS5-Living', state: 'on', playing: 'Astro Bot', version: '25.02-11.00.00', id: 'A1B2C3D4E5F6' },
    services: [],
  },
  {
    address: '192.168.1.51', mac: '98:5f:d3:21:51:02', maker: 'Microsoft', name: 'XboxSeriesX', model: 'Xbox', kind: 'game',
    console: { address: '192.168.1.51', platform: 'xbox', model: 'Xbox', name: 'XboxSeriesX', state: 'standby', id: 'F4000E0A1B2C3D4E' },
    services: [{ via: 'ssdp', type: 'urn:dial-multiscreen-org:device:dial:1' }],
  },
  {
    address: '192.168.1.52', mac: '10:82:86:3e:52:03', maker: 'Valve', name: 'steamdeck', hostname: 'steamdeck.local', model: 'Steam Deck', kind: 'game',
    console: { address: '192.168.1.52', platform: 'steam', model: 'Steam Deck', name: 'steamdeck', state: 'on', users: 1, in_game: true },
    services: [],
  },
  {
    address: '192.168.1.60', mac: '00:40:8c:aa:60:04', maker: 'Axis Communications', name: 'Front door', hostname: 'axis-00408caa6004.local', model: 'AXIS M3086-V',
    kind: 'camera', page: 'http://192.168.1.60/',
    services: [{ via: 'mdns', type: '_axis-video._tcp', name: 'Front door', port: 80 }],
  },
  {
    address: '192.168.1.71', mac: '50:91:e3:12:71:05', maker: 'TP-Link', name: 'Coffee maker', model: 'Kasa KP115', kind: 'smart',
    services: [],
  },
  {
    address: '192.168.1.72', mac: 'e8:68:e7:0a:72:06', maker: 'Espressif', name: 'garage-door', hostname: 'garage-door.local', model: 'ratgdo32',
    kind: 'smart',
    services: [{ via: 'mdns', type: '_esphomelib._tcp', name: 'garage-door', port: 6053, txt: { project_name: 'ratgdo.esphome', version: '2025.11.2' } }],
  },
  {
    address: '192.168.1.73', mac: '70:88:6b:14:15:6e', maker: 'Awair', name: 'AWAIR-ELEM-14156E', hostname: 'awair-14156e.local', model: 'Awair Element',
    kind: 'smart',
    services: [{ via: 'mdns', type: '_http._tcp', name: 'AWAIR-ELEM-14156E', port: 80 }],
  },
  {
    address: '192.168.1.74', mac: 'c4:5b:be:63:74:07', maker: 'Shelly', name: 'shellyplus1pm-porch', hostname: 'shellyplus1pm-porch.local', model: 'Shelly Plus 1PM',
    kind: 'smart', page: 'http://192.168.1.74/',
    services: [{ via: 'mdns', type: '_shelly._tcp', name: 'shellyplus1pm-porch', port: 80, txt: { gen: '2', app: 'Plus1PM' } }, { via: 'mdns', type: '_http._tcp', name: 'shellyplus1pm-porch', port: 80 }],
  },
  {
    address: '192.168.1.80', mac: '3c:22:fb:9a:80:08', maker: 'Apple', name: 'Sam’s MacBook Air', hostname: 'sams-macbook-air.local', kind: 'computer',
    services: [{ via: 'mdns', type: '_companion-link._tcp', name: 'Sam’s MacBook Air', port: 49152 }, { via: 'mdns', type: '_ssh._tcp', name: 'Sam’s MacBook Air', port: 22 }, { via: 'mdns', type: '_rfb._tcp', name: 'Sam’s MacBook Air', port: 5900 }],
  },
  {
    address: '192.168.1.81', mac: 'b6:1d:4e:72:81:09', private_mac: true, name: 'Alex’s iPhone', kind: 'personal',
    services: [{ via: 'mdns', type: '_companion-link._tcp', name: 'Alex’s iPhone', port: 49153 }],
  },
  {
    address: '192.168.1.90', mac: '00:0c:43:28:90:0a', maker: 'Ralink', kind: 'unknown',
    services: [],
  },
  {
    address: '172.18.0.2', mac: '02:42:ac:12:00:02', private_mac: true, name: 'mosquitto', kind: 'unknown', network: { kind: 'container', evidence: 'interface', interface: 'br-home' }, services: [],
  },
  {
    address: '172.18.0.3', mac: '02:42:ac:12:00:03', private_mac: true, name: 'jellyfin', kind: 'unknown', network: { kind: 'container', evidence: 'interface', interface: 'br-home' }, services: [],
  },
  {
    address: '172.18.0.4', mac: '02:42:ac:12:00:04', private_mac: true, name: 'grafana', kind: 'unknown', network: { kind: 'container', evidence: 'interface', interface: 'br-home' }, services: [],
  },
  {
    address: '172.18.0.5', mac: '02:42:ac:12:00:05', private_mac: true, name: 'paperless', kind: 'unknown', network: { kind: 'container', evidence: 'interface', interface: 'br-home' }, services: [],
  },
]

/** What looking closer at a host finds: a few open ports, by what kind of thing it is. */
function ports(h: NetworkHost): OpenPort[] {
  const web = (port: number, title: string, server?: string): OpenPort => ({
    port, usually: port === 443 ? 'https' : 'http', http: { url: `${port === 443 ? 'https' : 'http'}://${h.address}${port === 80 || port === 443 ? '' : `:${port}`}/`, status: 200, title, server, content_type: 'text/html' },
  })
  switch (h.kind) {
    case 'printer': return [web(80, 'HP OfficeJet Pro 9010 series', 'HP HTTP Server'), { port: 631, usually: 'ipp' }, { port: 9100, usually: 'raw printing' }]
    case 'router': return [{ port: 22, usually: 'ssh', greeting: 'SSH-2.0-OpenSSH_9.2' }, { port: 53, usually: 'dns' }, web(443, 'UniFi OS', 'nginx')]
    case 'storage': return [{ port: 22, usually: 'ssh', greeting: 'SSH-2.0-OpenSSH_8.2' }, { port: 445, usually: 'smb' }, { port: 1883, usually: 'mqtt' }, web(5000, 'Synology DiskStation', 'nginx')]
    case 'camera': return [web(80, 'AXIS', 'Apache'), { port: 554, usually: 'rtsp', greeting: 'RTSP/1.0 200 OK' }]
    case 'unknown': return [{ port: 23, usually: 'telnet', greeting: 'BusyBox v1.31.1 built-in shell (ash)' }, { port: 80, usually: 'http', http: { url: `http://${h.address}/`, status: 401, auth: 'Basic realm="IPCamera"', server: 'GoAhead-Webs' } }]
    default: return h.page ? [web(80, h.name ?? h.address)] : []
  }
}

export function mockNetwork(): NetworkView {
  return { scanning: false, scanned_at: Math.floor(Date.now() / 1000) - 600, hosts: HOSTS.map((h) => ({ ...h })) }
}

export function mockInspect(address: string): Inspection | null {
  const h = HOSTS.find((x) => x.address === address)
  return h ? { host: { ...h }, ports: ports(h) } : null
}

/** What the demo's plugins know about those hosts: rooms, the lights behind the Hue Bridge, and
 *  the access point or switch each one uses. */
export function mockNetworkFacts(): NetworkFacts {
  const facts = noFacts()
  const mac = (address: string) => HOSTS.find((h) => h.address === `192.168.1.${address}`)!.mac!.replace(/:/g, '')
  const rooms: Record<string, string[]> = {
    'Living room': ['6', '20', '31', '32', '50', '51', '52'], Kitchen: ['33', '71', '73'], Office: ['2', '3', '5', '40', '80'], Hallway: ['60'], Upstairs: ['7'], Garage: ['72', '74'],
  }
  for (const [room, list] of Object.entries(rooms)) for (const a of list) facts.areas.set(mac(a), room)
  const links: [string, boolean, string[]][] = [
    ['1', true, ['3']],
    ['3', true, ['2', '5', '6', '7', '20', '40', '50', '60']],
    ['6', false, ['31', '32', '33', '51', '52', '71', '73', '81']],
    ['7', false, ['72', '74', '80']],
  ]
  for (const [to, wired, list] of links) for (const a of list) facts.uplinks.set(mac(a), { to: mac(to), wired })
  facts.children.set(mac('20'), ['Desk lamp', 'Hallway light', 'Kitchen lights', 'Living room lamp', 'Porch light', 'Reading light']
    .map((name) => ({ id: name, name, art: 'lamp' })))
  return facts
}
