import { describe, expect, it } from 'vitest'
import { plainHost, showLink } from './setupLinks'

describe('plainHost', () => {
  it.each([
    'console.local', '192.168.1.10', 'unvr', 'my-nvr.home.arpa', 'console.local:8443', '10.0.0.2:443', '[fd00::1]', '[fd00::1]:8443', '  nvr.local  ',
  ])('takes %s', (v) => expect(plainHost(v)).toBe(v.trim()))

  it.each([
    '', ' ', 'https://console.local', 'console.local/protect', 'admin@console.local', 'console.local?x=1', 'console.local#x',
    'con sole.local', 'console.local:', 'console.local:0', 'console.local:70000', 'console.local:abc', '-bad.local', 'bad-.local',
    'a..b', 'console.local.', 'fd00::1', 'javascript:alert(1)', 'evil.example\\@x', 'x'.repeat(300), '%65vil.example',
  ])('refuses %j', (v) => expect(plainHost(v)).toBeNull())

  it('refuses what is not a string', () => {
    expect(plainHost(undefined)).toBeNull()
    expect(plainHost(['console.local'])).toBeNull()
    expect(plainHost(42)).toBeNull()
  })
})

describe('showLink', () => {
  const link = { title: 'Open UniFi Protect', url: 'https://{config.host}/protect/', qr: true }

  it('fills the host from the saved settings', () => {
    expect(showLink(link, { host: '192.168.1.10' })).toEqual({ title: 'Open UniFi Protect', href: 'https://192.168.1.10/protect/', host: '192.168.1.10', qr: true })
    expect(showLink(link, { host: 'NVR.local:8443' })).toMatchObject({ href: 'https://nvr.local:8443/protect/', host: 'nvr.local:8443' })
    // The scheme's default port drops out of the address.
    expect(showLink(link, { host: 'nvr.local:443' })).toMatchObject({ href: 'https://nvr.local/protect/', host: 'nvr.local' })
    expect(showLink({ title: 'Open', url: 'http://{config.host}' }, { host: '[fd00::1]:8080' })).toMatchObject({ href: 'http://[fd00::1]:8080/', host: '[fd00::1]:8080', qr: false })
  })

  it('shows the link disabled until the setting holds a plain host', () => {
    const title = (f: string) => (f === 'host' ? 'Console address' : f)
    for (const host of [undefined, '', 'https://nvr.local', 'nvr.local/x', 'user@nvr.local', 'evil.example#', 'nvr local', '0x7f.1']) {
      expect(showLink(link, host === undefined ? {} : { host }, undefined, title)).toEqual({ title: 'Open UniFi Protect', href: null, host: '', needs: 'Console address', qr: true })
    }
    expect(showLink(link, undefined)?.href).toBeNull()
  })

  it('never fills a link from a secret', () => {
    expect(showLink({ title: 'Key', url: 'https://{config.api_key}/' }, { api_key: 'nvr.local' }, { api_key: true })).toBeNull()
  })

  it('keeps fixed links to plain https without credentials', () => {
    expect(showLink({ title: 'Create a token', url: 'https://pushover.net/apps/build' }, {})).toEqual({ title: 'Create a token', href: 'https://pushover.net/apps/build', host: 'pushover.net', qr: false })
    for (const url of [
      'http://pushover.net/', 'javascript:alert(1)', 'data:text/html,x', 'https://user:pw@pushover.net/', 'https://pushover.net:8443/',
      'https://{config.host}.evil.example/', 'https://evil.example/?h={config.host}', 'https://{config.host}@evil.example/', 'ftp://{config.host}/',
      'https://push over.net/', `https://pushover.net/${'x'.repeat(600)}`, '//pushover.net/',
    ]) expect(showLink({ title: 'x', url }, { host: 'nvr.local' })).toBeNull()
    expect(showLink({ title: '', url: 'https://pushover.net/' }, {})).toBeNull()
    expect(showLink({ title: 'x'.repeat(81), url: 'https://pushover.net/' }, {})).toBeNull()
  })
})
