import { expect, it } from 'vitest'
import { deviceIconKey, deviceIdentity } from './deviceIdentity'
import type { NetworkHost } from './types'
import { loadCatalogs, resolveIcon } from '@/icons/catalog'

const host = (fields: Partial<NetworkHost> = {}): NetworkHost => ({ address: '192.168.1.10', kind: 'unknown', services: [], ...fields })

it('recognizes reported models and selected mDNS fields before names', () => {
  expect(deviceIdentity(host({ model: 'iPhone15,2', name: 'PS5' }))).toMatchObject({ product: 'iPhone', icon: 'lucide:smartphone', source: 'model' })
  expect(deviceIdentity(host({ console: { platform: 'playstation', model: 'PS5', state: 'on', playing: 'iPhone Simulator' } }))).toMatchObject({ product: 'PlayStation 5', icon: 'si:playstation5' })
  expect(deviceIdentity(host({ services: [{ via: 'mdns', type: '_ipp._tcp', txt: { ty: 'HP LaserJet Pro M404dn' } }] }))).toMatchObject({ kind: 'printer', icon: 'mdi:printer', brandIcon: 'si:hp' })
  expect(deviceIdentity(host({ services: [{ via: 'mdns', type: '_device-info._tcp', txt: { model: 'MacBookPro18,3' } }] }))).toMatchObject({ product: 'MacBook', kind: 'computer' })
})

it('keeps names as hints and never guesses a product from a network-card vendor', () => {
  expect(deviceIdentity(host({ maker: 'Apple, Inc.' }))).toMatchObject({ kind: 'unknown', source: 'kind', brandIcon: 'si:apple' })
  expect(deviceIdentity(host({ maker: 'Apple, Inc.', private_mac: true })).brandIcon).toBeUndefined()
  expect(deviceIdentity(host({ name: 'Sam’s iPhone', kind: 'personal' }))).toMatchObject({ product: 'iPhone', source: 'name' })
  expect(deviceIdentity(host({ name: 'iPhone printer', kind: 'printer' }))).toMatchObject({ kind: 'printer', source: 'kind' })
  expect(deviceIdentity(host({ name: 'notaniphone', services: [{ via: 'mdns', type: '_http._tcp', txt: { note: 'PS5' } }] })).product).toBeUndefined()
  expect(deviceIdentity(host({ kind: 'this', model: 'Mac mini' }))).toMatchObject({ kind: 'this', icon: 'mdi:server' })
})

it('uses type and vendor together without calling every HP machine a printer', () => {
  expect(deviceIdentity(host({ kind: 'computer', maker: 'Hewlett-Packard' }))).toMatchObject({ kind: 'computer', icon: 'mdi:laptop', brandIcon: 'si:hp' })
  expect(deviceIdentity(host({ maker: 'HP', services: [{ via: 'mdns', type: '_ipps._tcp.local.' }] }))).toMatchObject({ kind: 'printer', brandIcon: 'si:hp' })
  expect(deviceIdentity(host({ kind: 'router', model: 'Synology RT2600ac' }))).toMatchObject({ kind: 'router', brandIcon: 'si:synology', source: 'kind' })
  expect(deviceIdentity(host({ kind: 'computer', model: 'HP Envy 17' }))).toMatchObject({ kind: 'computer', brandIcon: 'si:hp', source: 'kind' })
})

it('keys assignments by a device identity, never an IP or friendly display name', () => {
  expect(deviceIconKey(host({ mac: 'AA-BB-CC-11-22-33' }))).toBe('mac:aabbcc112233')
  expect(deviceIconKey(host({ hostname: 'Printer.local.' }))).toBe('host:printer.local')
  expect(deviceIconKey(host({ name: 'Printer' }))).toBeNull()
  expect(deviceIconKey(host({ mac: '00:00:00:00:00:00' }))).toBeNull()
})

it('recognizes Apple model fields and mobile services without calling every Apple device an iPhone', () => {
  const services = [{ via: 'mdns' as const, type: '_companion-link._tcp', name: 'Alex’s iPhone' }]
  expect(deviceIdentity(host({ kind: 'computer', services }))).toMatchObject({ product: 'iPhone', kind: 'personal', source: 'name' })
  expect(deviceIdentity(host({ kind: 'computer', services: [{ ...services[0]!, name: 'Living room', txt: { rpMd: 'iPad13,4' } }] }))).toMatchObject({ product: 'iPad', kind: 'personal', source: 'model' })
  expect(deviceIdentity(host({ services: [{ ...services[0]!, name: 'Anonymous' }] }))).toMatchObject({ product: 'Apple device', kind: 'unknown' })
  expect(deviceIdentity(host({ services: [{ via: 'mdns', type: '_apple-mobdev2._tcp' }] }))).toMatchObject({ product: 'Apple mobile device', kind: 'personal' })
})

it('recognizes Awair, Onkyo and Plex from the evidence the scan already collects', () => {
  expect(deviceIdentity(host({ name: 'AWAIR-ELEM-14156E' }))).toMatchObject({ product: 'Awair', icon: 'mdi:air-filter', brandMark: 'AW' })
  expect(deviceIdentity(host({ model: 'Onkyo TX-NR6100', kind: 'media' }))).toMatchObject({ product: 'Onkyo', icon: 'mdi:audio-video', brandMark: 'ON' })
  expect(deviceIdentity(host({ maker: 'Onkyo Corporation', kind: 'media', name: 'Living room' }))).toMatchObject({ kind: 'media', brandMark: 'ON' })
  expect(deviceIdentity(host({ plugins: ['dev.runewatt.examples.plex'] }))).toMatchObject({ product: 'Plex', icon: 'si:plex' })
  expect(deviceIdentity(host({ kind: 'storage', plugins: ['dev.runewatt.examples.plex'] }))).toMatchObject({ kind: 'storage', icon: 'mdi:nas', brandIcon: 'si:plex' })
})

it('has a bundled glyph for representative products and brands', async () => {
  await loadCatalogs()
  for (const model of ['PS5', 'PS4', 'Xbox', 'Steam Deck', 'Nintendo Switch', 'iPhone15,2', 'iPad', 'MacBookPro18,3', 'iMac', 'Mac mini', 'AppleTV6,2', 'HomePod', 'Pixel 8', 'Galaxy S24', 'Chromecast', 'HP LaserJet', 'Epson EcoTank', 'Synology DiskStation', 'Sonos One']) {
    const identity = deviceIdentity(host({ model }))
    expect(identity.product, model).toBeTruthy()
    expect(resolveIcon(identity.icon).missing, identity.icon).toBe(false)
    if (identity.brandIcon) expect(resolveIcon(identity.brandIcon).missing, identity.brandIcon).toBe(false)
  }
}, 30_000)
