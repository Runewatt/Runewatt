import { describe, expect, it } from 'vitest'
import { NEWS } from './news'
import { newsDestination, waitForNewsTarget } from './newsDestinations'

describe('news destinations', () => {
  const destination = (id: string) => newsDestination(NEWS.find(n => n.id === id)!)
  it('links to an exact plugin, field or network panel and skips contextual announcements', () => {
    expect(destination('plex')).toEqual({ path: '/plugins?plugin=runewatt.plex', target: 'feature-plugin-runewatt.plex' })
    expect(destination('mqtt-controls-triggers')).toEqual({ path: '/plugins?plugin=runewatt.mqtt', target: 'feature-plugin-runewatt.mqtt' })
    expect(destination('other-addresses')).toEqual({ path: '/settings/home#setting-other_urls', target: 'setting-other_urls' })
    expect(destination('network-groups')?.target).toBe('network-panel')
    expect(destination('offline-icon-packs')).toBeUndefined()
    expect(destination('media-controls')).toBeUndefined()
  })
  it('reports missing targets without pretending they opened', async () => {
    expect(await waitForNewsTarget('missing-feature', 10)).toBeNull()
  })
})
