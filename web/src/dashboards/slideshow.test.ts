import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { Card, PictureSource, SourceItems } from './types'

// The card and editor reach the server through the picture-sources store, the dashboards store and
// the session: stand-ins here. The helpers that build picture addresses stay real.
const fake = vi.hoisted(() => ({
  sources: [] as unknown[],
  items: vi.fn(),
  add: vi.fn(),
  refresh: vi.fn(),
  listArtwork: vi.fn(),
  mode: 'live' as string,
  admin: false,
}))
vi.mock('./pictureSources', async (orig) => ({
  ...(await orig<typeof import('./pictureSources')>()),
  usePictureSources: () => fake,
}))
vi.mock('./store', () => ({ useDashboards: () => ({ listArtwork: fake.listArtwork }) }))
vi.mock('@/stores/hass', () => ({ useHass: () => ({ mode: fake.mode, httpSession: () => null }) }))
vi.mock('@/stores/accounts', () => ({ useAccounts: () => ({ me: { is_admin: fake.admin }, refresh: async () => {} }) }))
vi.mock('@/components/Icon.vue', () => ({ default: { render: () => null } }))
import SlideshowCard from './cards/SlideshowCard.vue'
import SlideshowFields from './SlideshowFields.vue'
import ScreenMode from './ScreenMode.vue'
import { pictureSrc, pictureWidth } from './pictureSources'
import { PictureSourcesMock } from './pictureSourcesMock'
import { DashboardsMock } from './mock'

let app: App | null = null
async function flush() {
  for (let i = 0; i < 6; i++) {
    await Promise.resolve()
    await nextTick()
  }
}
function mount(render: () => ReturnType<typeof h>) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const pinia = createPinia()
  setActivePinia(pinia)
  app = createApp({ render }).use(pinia)
  app.mount(el)
  return el
}

const listOf = (names: string[], over: Partial<SourceItems> = {}): SourceItems => ({
  source: { id: 'photos', name: 'Photos', kind: 'folder', builtin: false, count: names.length },
  items: names.map((name, i) => ({ id: `id${i}`, name, date: `2026-12-0${i + 1}T00:00:00Z` })),
  path: '/api/runewatt/pictures/photos/',
  token: 'tok',
  expires: Math.floor(Date.now() / 1000) + 3600,
  ...over,
})

let decoded: string[] = []
beforeEach(() => {
  decoded = []
  fake.mode = 'live'
  fake.admin = false
  fake.sources = []
  fake.items.mockReset()
  fake.add.mockReset()
  fake.refresh.mockReset().mockResolvedValue([])
  fake.listArtwork.mockReset().mockResolvedValue([])
  // jsdom loads no images: decoding one succeeds at once, and is noted.
  HTMLImageElement.prototype.decode = function (this: HTMLImageElement) {
    decoded.push(this.src)
    return Promise.resolve()
  }
})
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('picture addresses', () => {
  it('asks for the width that suits the box and screen, and only same-server paths', () => {
    expect(pictureWidth(300, 1)).toBe(480)
    expect(pictureWidth(600, 2)).toBe(1440)
    expect(pictureWidth(5000, 2)).toBe(2048)
    const l = listOf(['a'])
    expect(pictureSrc(l, l.items[0]!, 960)).toBe('/api/runewatt/pictures/photos/id0?w=960&token=tok')
    expect(pictureSrc({ ...l, path: 'https://elsewhere.example/' }, l.items[0]!, 960)).toBeNull()
    expect(pictureSrc(l, { ...l.items[0]!, src: 'javascript:alert(1)' }, 960)).toBeNull()
  })
})

describe('the slideshow card', () => {
  const card = (options: Card['options']): Card => ({ id: 's', type: 'slideshow', options: { source: 'photos', interval: 10, ...options } })

  it('shows the first picture, has the next one decoded, and moves on after the interval', async () => {
    vi.useFakeTimers()
    fake.items.mockResolvedValue(listOf(['b', 'a', 'c']))
    const el = mount(() => h(SlideshowCard, { card: card({ order: 'name', caption: 'name' }) }))
    await flush()
    expect(fake.items).toHaveBeenCalledWith('photos')
    const shown = () => el.querySelector<HTMLImageElement>('.slide:not(.out) .pic')
    expect(shown()?.alt).toBe('a')
    expect(el.querySelector('.caption')?.textContent).toBe('a')
    // The next picture is already loading while the first shows.
    expect(decoded.some((s) => s.includes('id0'))).toBe(true)
    await vi.advanceTimersByTimeAsync(10_000)
    await flush()
    expect(shown()?.alt).toBe('b')
  })

  it('stands still while the page is hidden', async () => {
    vi.useFakeTimers()
    fake.items.mockResolvedValue(listOf(['a', 'b', 'c']))
    const el = mount(() => h(SlideshowCard, { card: card({ order: 'name' }) }))
    await flush()
    const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
    document.dispatchEvent(new Event('visibilitychange'))
    await vi.advanceTimersByTimeAsync(60_000)
    await flush()
    expect(el.querySelector<HTMLImageElement>('.slide:not(.out) .pic')?.alt).toBe('a')
    hidden.mockReturnValue(false)
    document.dispatchEvent(new Event('visibilitychange'))
    await vi.advanceTimersByTimeAsync(10_000)
    await flush()
    expect(el.querySelector<HTMLImageElement>('.slide:not(.out) .pic')?.alt).toBe('b')
  })

  it('shows a contained picture over a blurred copy of itself', async () => {
    fake.items.mockResolvedValue(listOf(['a']))
    const el = mount(() => h(SlideshowCard, { card: card({ fit: 'contain' }) }))
    await flush()
    expect(el.querySelector('.slideshow')?.classList.contains('contain')).toBe(true)
    expect(el.querySelector('.slide .blur')?.getAttribute('aria-hidden')).toBe('true')
  })

  it('does not fade when crossfade is off', async () => {
    fake.items.mockResolvedValue(listOf(['a']))
    const el = mount(() => h(SlideshowCard, { card: card({ crossfade: false }) }))
    await flush()
    expect(el.querySelector('.slideshow')?.classList.contains('fade')).toBe(false)
  })

  it('says so when the source can’t be shown, or is empty', async () => {
    fake.items.mockResolvedValue(null)
    let el = mount(() => h(SlideshowCard, { card: card({}) }))
    await flush()
    expect(el.textContent).toContain('These pictures can’t be shown here.')
    app!.unmount()
    fake.items.mockResolvedValue(listOf([]))
    el = mount(() => h(SlideshowCard, { card: card({}) }))
    await flush()
    expect(el.textContent).toContain('No pictures yet.')
  })
})

describe('the slideshow editor', () => {
  const src = (over: Partial<PictureSource>): PictureSource => ({ id: 'library', name: 'All my pictures', kind: 'album', builtin: true, count: 2, ...over })

  it('picks a source and offers only an album to someone who isn’t an admin', async () => {
    fake.sources = [src({}), src({ id: 'trip', name: 'Trip', builtin: false, count: 1 })]
    const c = reactive<Card>({ id: 's', type: 'slideshow', options: { source: 'library' } })
    const el = mount(() => h(SlideshowFields, { card: c }))
    await flush()
    expect(fake.refresh).toHaveBeenCalled()
    const pick = el.querySelector<HTMLSelectElement>('[data-testid="slideshow-source"]')!
    expect([...pick.options].map((o) => o.textContent)).toEqual(['All my pictures (2 pictures)', 'Trip (1 picture)'])
    pick.value = 'trip'
    pick.dispatchEvent(new Event('change'))
    expect(c.options?.source).toBe('trip')
    el.querySelector<HTMLButtonElement>('[data-testid="slideshow-new-source"]')!.click()
    await flush()
    const kinds = [...el.querySelectorAll<HTMLInputElement>('[data-testid="slideshow-make"] input[type="radio"]')].map((r) => r.value)
    expect(kinds).toEqual(['album'])
  })

  it('makes an album from library pictures and shows it', async () => {
    fake.sources = [src({})]
    fake.listArtwork.mockResolvedValue([
      { source: 'user', asset_id: 'a'.repeat(64), name: 'Beach', content_type: 'image/jpeg', width: 1, height: 1, bytes: 1, added_at: '', used_by: [] },
      { source: 'pack', asset_id: 'b'.repeat(64), pack_id: 'p', pack_name: 'P', path: 'x.png', width: 1, height: 1 },
    ])
    fake.add.mockResolvedValue(src({ id: 'summer', name: 'Summer', builtin: false }))
    const c = reactive<Card>({ id: 's', type: 'slideshow', options: { source: 'library' } })
    const el = mount(() => h(SlideshowFields, { card: c }))
    await flush()
    el.querySelector<HTMLButtonElement>('[data-testid="slideshow-new-source"]')!.click()
    await flush()
    const make = el.querySelector('[data-testid="slideshow-make"]')!
    const boxes = make.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')
    expect(boxes).toHaveLength(1)
    boxes[0]!.click()
    const name = make.querySelector<HTMLInputElement>('input.input')!
    name.value = 'Summer'
    name.dispatchEvent(new Event('input'))
    await flush()
    el.querySelector<HTMLButtonElement>('[data-testid="slideshow-create"]')!.click()
    await flush()
    expect(fake.add).toHaveBeenCalledWith({ kind: 'album', name: 'Summer', pictures: ['a'.repeat(64)] })
    expect(c.options?.source).toBe('summer')
    expect(el.querySelector('[data-testid="slideshow-make"]')).toBeNull()
  })

  it('lets an admin add a folder or an image address', async () => {
    fake.admin = true
    fake.add.mockResolvedValue(src({ id: 'cam', name: 'Cam', kind: 'url', builtin: false }))
    const c = reactive<Card>({ id: 's', type: 'slideshow', options: { source: 'library' } })
    const el = mount(() => h(SlideshowFields, { card: c }))
    await flush()
    el.querySelector<HTMLButtonElement>('[data-testid="slideshow-new-source"]')!.click()
    await flush()
    const radios = [...el.querySelectorAll<HTMLInputElement>('[data-testid="slideshow-make"] input[type="radio"]')]
    expect(radios.map((r) => r.value)).toEqual(['album', 'folder', 'url'])
    radios[2]!.click()
    await flush()
    const inputs = el.querySelectorAll<HTMLInputElement>('[data-testid="slideshow-make"] input.input')
    const set = (i: number, v: string) => {
      inputs[i]!.value = v
      inputs[i]!.dispatchEvent(new Event('input'))
    }
    set(0, 'Cam')
    set(1, 'http://192.168.1.20/still.jpg')
    set(2, '5')
    await flush()
    el.querySelector<HTMLButtonElement>('[data-testid="slideshow-create"]')!.click()
    await flush()
    expect(fake.add).toHaveBeenCalledWith({ kind: 'url', name: 'Cam', url: 'http://192.168.1.20/still.jpg', every_minutes: 5 })
    expect(c.options?.source).toBe('cam')
  })
})

describe('screen mode', () => {
  let request: ReturnType<typeof vi.fn>
  let release: ReturnType<typeof vi.fn>
  let released: (() => void) | null
  beforeEach(() => {
    released = null
    release = vi.fn(async () => {})
    request = vi.fn(async () => ({ release, addEventListener: (_: string, f: () => void) => (released = f) }))
    Object.defineProperty(navigator, 'wakeLock', { value: { request }, configurable: true })
  })
  afterEach(() => {
    delete (navigator as { wakeLock?: unknown }).wakeLock
  })

  it('keeps the screen awake, and asks again when the page comes back', async () => {
    mount(() => h(ScreenMode, { canExit: true }, () => h('p', 'card')))
    await flush()
    expect(request).toHaveBeenCalledWith('screen')
    expect(document.querySelector('[data-testid="screen-mode"]')?.textContent).toContain('card')
    // The browser lets go when the page is hidden; coming back asks again.
    request.mockClear()
    document.dispatchEvent(new Event('visibilitychange'))
    await flush()
    expect(request).not.toHaveBeenCalled() // still held
    released!()
    document.dispatchEvent(new Event('visibilitychange'))
    await flush()
    expect(request).toHaveBeenCalledWith('screen')
    app!.unmount()
    app = null
    await flush()
    expect(release).toHaveBeenCalled()
  })

  it('hides the pointer when it is still, and shows it when it moves', async () => {
    vi.useFakeTimers()
    mount(() => h(ScreenMode, { canExit: true }, () => h('p', 'card')))
    await flush()
    const screen = document.querySelector<HTMLElement>('[data-testid="screen-mode"]')!
    expect(screen.classList.contains('idle')).toBe(false)
    await vi.advanceTimersByTimeAsync(3000)
    expect(screen.classList.contains('idle')).toBe(true)
    screen.dispatchEvent(new Event('pointermove'))
    await nextTick()
    expect(screen.classList.contains('idle')).toBe(false)
  })

  it('leaves with Esc or the button when it may, and not from a share link', async () => {
    const exits: number[] = []
    mount(() => h(ScreenMode, { canExit: true, onExit: () => exits.push(1) }, () => h('p', 'card')))
    await flush()
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    document.querySelector<HTMLButtonElement>('.screen .exit')!.click()
    expect(exits).toHaveLength(2)
    app!.unmount()
    exits.length = 0
    mount(() => h(ScreenMode, { canExit: false, onExit: () => exits.push(1) }, () => h('p', 'card')))
    await flush()
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    expect(document.querySelector('.screen .exit')).toBeNull()
    expect(exits).toHaveLength(0)
  })
})

describe('demo picture sources', () => {
  const setup = () => {
    const dash = new DashboardsMock(() => [])
    return { dash, ps: new PictureSourcesMock(dash) }
  }

  it('lists all my pictures and a folder of bundled photos', () => {
    const { ps } = setup()
    const list = ps.handle({ type: 'runewatt/pictures/sources/list' }) as PictureSource[]
    expect(list.map((s) => s.id)).toEqual(['library', 'photos'])
    const got = ps.handle({ type: 'runewatt/pictures/sources/items', source_id: 'photos' }) as SourceItems & { items: { src: string }[] }
    expect(got.items.length).toBeGreaterThan(2)
    for (const i of got.items) expect(pictureSrc(got, i, 960)).toBe(i.src)
  })

  it('keeps albums with the library and refuses what the server refuses', () => {
    const { dash, ps } = setup()
    dash.pictures.push({ entry: { source: 'user', asset_id: 'a'.repeat(64), name: 'Beach', content_type: 'image/png', width: 1, height: 1, bytes: 1, added_at: '2026-12-01T00:00:00Z' }, data: 'iVBORw0KGgo=', type: 'image/png' })
    const made = ps.handle({ type: 'runewatt/pictures/sources/add', kind: 'album', name: 'Summer', pictures: ['a'.repeat(64)] }) as PictureSource
    expect(made).toMatchObject({ id: 'summer', kind: 'album', count: 1 })
    expect(dash.pictures[0]!.entry.albums).toEqual(['summer'])
    const items = ps.handle({ type: 'runewatt/pictures/sources/items', source_id: 'summer' }) as SourceItems & { items: { src: string }[] }
    expect(items.items[0]!.src).toBe('data:image/png;base64,iVBORw0KGgo=')
    expect(() => ps.handle({ type: 'runewatt/pictures/sources/add', kind: 'folder', name: 'Etc', path: '/etc' })).toThrow(/not inside a picture folder/)
    expect(() => ps.handle({ type: 'runewatt/pictures/sources/add', kind: 'url', name: 'X', url: 'file:///etc/passwd' })).toThrow(/http/)
    expect(() => ps.handle({ type: 'runewatt/pictures/sources/remove', source_id: 'library' })).toThrow(/built-in/)
  })

  it('asks before removing a source a dashboard shows', () => {
    const { ps } = setup()
    const first = ps.handle({ type: 'runewatt/pictures/sources/remove', source_id: 'photos' }) as { removed: boolean; used_by: { id?: string }[] }
    expect(first.removed).toBe(false)
    expect(first.used_by.map((u) => u.id)).toContain('showcase-wall')
    expect(ps.handle({ type: 'runewatt/pictures/sources/remove', source_id: 'photos', force: true })).toMatchObject({ removed: true })
    expect((ps.handle({ type: 'runewatt/pictures/sources/list' }) as PictureSource[]).map((s) => s.id)).toEqual(['library'])
  })
})
