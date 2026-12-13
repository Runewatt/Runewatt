import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, type App } from 'vue'
import en from '@/i18n/locales/en.json'
import type { PluginUi, UiEntity } from '../../../sdk/ui'
import { CALLOUT, artModeKey, canPair, connectionKey, connectionOf, deviceName, emptyKey, siblings, usable } from './gallery-status'
import Gallery from './Gallery.vue'

vi.mock('@/components/NewPip.vue', () => ({ default: { render: () => null } }))

const tv = (attributes: Record<string, unknown>): UiEntity => ({ entity_id: 'media_player.living_room', state: 'on', attributes: { friendly_name: 'Living Room', frame_art: true, ...attributes } })
const both = [
  { entity_id: 'media_player.living_room', name: 'Living Room', connection: 'not_paired', art_supported: true, frame_art: true },
  { entity_id: 'media_player.fireplace', name: 'Fireplace', connection: 'paired', art_supported: true, frame_art: true },
  { entity_id: 'media_player.den', name: 'Den', connection: 'paired', art_supported: false, frame_art: false },
]

describe('gallery device status', () => {
  it('reads what the plugin reports, and assumes a working device when it reports nothing', () => {
    expect(connectionOf(tv({ connection: 'waiting' }))).toBe('waiting')
    expect(connectionOf(tv({ connection: 'something new' }))).toBeNull()
    expect(connectionOf(tv({}))).toBeNull()
    expect(usable(null)).toBe(true)
    expect(usable('paired')).toBe(true)
    expect(usable('unreachable')).toBe(true)
    for (const c of ['not_paired', 'waiting', 'refused'] as const) expect(usable(c)).toBe(false)
    expect(['not_paired', 'refused', 'waiting', 'paired', null].map(c => canPair(c as never))).toEqual([true, true, false, false, false])
    expect(deviceName(tv({ tv_name: 'Fireplace' }))).toBe('Fireplace')
    expect(deviceName(tv({}))).toBe('Living Room')
  })

  it('lists the other TVs, dropping anything malformed or repeated', () => {
    const list = siblings(tv({ tvs: [...both, both[1], { entity_id: 'not an id' }, null, 'x'] }))
    expect(list.map(s => [s.entity_id, s.connection, s.gallery])).toEqual([
      ['media_player.living_room', 'not_paired', true],
      ['media_player.fireplace', 'paired', true],
      ['media_player.den', 'paired', false],
    ])
    expect(siblings(tv({ tvs: 'nope' }))).toEqual([])
    expect(connectionKey(list[2]!)).toBe('fg.tv_not_frame')
    expect(connectionKey({ connection: null, art_supported: null })).toBe('fg.tv_unknown')
  })

  it('says why Art Mode and the photos are unknown instead of "Status unknown" and "0"', () => {
    expect(artModeKey(true, 'paired', true)).toBe('fg.on')
    expect(artModeKey(null, 'not_paired', false)).toBe('fg.mode_unpaired')
    expect(artModeKey(null, 'waiting', false)).toBe('fg.mode_waiting')
    expect(artModeKey(null, 'unreachable', false)).toBe('fg.mode_unreachable')
    expect(artModeKey(null, 'paired', false)).toBe('fg.mode_not_loaded')
    expect(artModeKey(null, null, true)).toBe('fg.mode_unavailable')
    expect(emptyKey('refused', false)).toBe('fg.empty_unpaired')
    expect(emptyKey('paired', false)).toBe('fg.empty_not_loaded')
    expect(emptyKey('paired', true)).toBe('fg.empty')
  })

  it('has English for every key it can pick', () => {
    const keys = [
      ...(['paired', 'not_paired', 'waiting', 'refused', 'unreachable', null] as const).flatMap(c => [connectionKey({ connection: c, art_supported: null }), artModeKey(null, c, false), artModeKey(null, c, true), emptyKey(c, false), emptyKey(c, true)]),
      ...Object.values(CALLOUT).flat(),
      connectionKey({ connection: 'paired', art_supported: false }),
    ]
    expect(keys.filter(k => !(k in en))).toEqual([])
  })
})

describe('Frame gallery page', () => {
  let app: App | undefined
  let entity: UiEntity
  let calls: [string, Record<string, unknown>][]
  let opened: (string | undefined)[]
  beforeEach(() => {
    vi.useFakeTimers()
    vi.stubGlobal('confirm', () => true)
    vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
    calls = []
    opened = []
  })
  afterEach(() => { app?.unmount(); app = undefined; document.body.innerHTML = ''; vi.unstubAllGlobals(); vi.useRealTimers() })

  async function mount() {
    const api: PluginUi = {
      context: { pluginId: 'runewatt.samsung_tv', pageId: 'gallery', entityId: entity.entity_id, placement: 'page', demo: false },
      entities: async () => [entity],
      call: async <T,>(service: string, data: Record<string, unknown> = {}) => { calls.push([service, data]); return {} as T },
      openPage: async (id?: string) => { opened.push(id) },
    }
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp({ render: () => h(Gallery, { api, definition: { type: 'gallery', request: 'samsung_tv.art_request', job: 'samsung_tv.art_job', upload_begin: 'samsung_tv.art_upload_begin', upload_chunk: 'samsung_tv.art_upload_chunk', pair: 'samsung_tv.pair' } }) })
    app.mount(el)
    await flush()
    return el
  }
  async function flush() { await nextTick(); await vi.advanceTimersByTimeAsync(0); await nextTick() }
  const button = (el: HTMLElement, text: string) => [...el.querySelectorAll('button')].find(b => b.textContent?.trim() === text)

  it('explains an unpaired TV, pairs it from the page and notices when the TV allows it', async () => {
    entity = tv({ connection: 'not_paired', tv_name: 'Living Room', tvs: both })
    const el = await mount()
    expect(el.textContent).toContain('Living Room isn’t paired yet')
    expect(el.textContent).toContain('Pair this TV first')
    expect(el.textContent).not.toContain('Status unknown')
    expect(el.textContent).toContain('show up here once it’s paired')
    expect(button(el, 'Refresh')?.disabled).toBe(true)
    button(el, 'Pair with this TV')!.click()
    await flush()
    expect(calls).toEqual([['samsung_tv.pair', {}]])
    expect(el.textContent).toContain('Waiting for Living Room')
    // The TV says yes; the page sees it on its next look.
    entity = tv({ connection: 'paired', tv_name: 'Living Room', tvs: both })
    await vi.advanceTimersByTimeAsync(4000)
    await flush()
    expect(el.textContent).toContain('Paired with Living Room')
    expect(el.textContent).toContain('Press Refresh to read it')
    expect(button(el, 'Refresh')?.disabled).toBe(false)
  })

  it('lists every TV and opens another Frame TV’s gallery', async () => {
    entity = tv({ connection: 'not_paired', tvs: both })
    const el = await mount()
    const items = [...el.querySelectorAll('.tvs li')].map(li => li.textContent)
    expect(items).toEqual(['Living RoomNot paired yetShown here', 'FireplacePairedShow its art', 'DenNot a Frame TV'])
    button(el, 'Show its art')!.click()
    expect(opened).toEqual(['media_player.fireplace'])
  })

  it('tells how to undo a refusal and when the TV is out of reach', async () => {
    entity = tv({ connection: 'refused', connection_error: 'plugin text' })
    let el = await mount()
    expect(el.textContent).toContain('Device Connection Manager')
    expect(el.textContent).not.toContain('plugin text')
    expect(button(el, 'Pair again')).toBeDefined()
    app!.unmount()
    entity = tv({ connection: 'unreachable', address: '192.168.0.17', connection_error: 'couldn’t reach Living Room' })
    el = await mount()
    expect(el.textContent).toContain('no answer from Living Room at 192.168.0.17')
    expect(el.textContent).toContain('couldn’t reach Living Room')
    expect(button(el, 'Pair with this TV')).toBeUndefined()
  })
})
