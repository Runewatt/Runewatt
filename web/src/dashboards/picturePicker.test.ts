import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, nextTick, type App } from 'vue'
import { createPinia, setActivePinia } from 'pinia'
import type { ArtworkEntry, PictureDeleteResult, UserPicture } from './types'

// The picker talks to the server through the dashboards store: a stand-in here.
const fake = vi.hoisted(() => ({
  art: [] as unknown[],
  listArtwork: vi.fn(),
  uploadPicture: vi.fn(),
  renamePicture: vi.fn(),
  deletePicture: vi.fn(),
  resolveAsset: vi.fn(() => null),
}))
vi.mock('./store', () => ({ useDashboards: () => fake }))
vi.mock('@/components/Icon.vue', () => ({ default: { render: () => null } }))
vi.mock('@/components/NewPip.vue', () => ({ default: { render: () => null } }))
import PicturePicker from './PicturePicker.vue'

const ID = 'a'.repeat(64)
const mine = (over: Partial<UserPicture> = {}): UserPicture => ({
  source: 'user', asset_id: ID, name: 'Garden', content_type: 'image/jpeg', width: 800, height: 600, bytes: 1000,
  added_at: '2026-12-14T00:00:00Z', used_by: [], ...over,
})
const pack: ArtworkEntry = { source: 'pack', asset_id: 'b'.repeat(64), pack_id: 'runewatt.theme_hana', pack_name: 'Hana', path: 'assets/window.webp', width: 1600, height: 1000 }

let app: App | null = null
const picks: (string | null)[] = []

async function flush() {
  for (let i = 0; i < 4; i++) {
    await Promise.resolve()
    await nextTick()
  }
}

async function mount(modelValue?: string, extra: Record<string, unknown> = {}) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  const pinia = createPinia()
  setActivePinia(pinia)
  app = createApp({ render: () => h(PicturePicker, { modelValue, ...extra, onPick: (a: string | null) => picks.push(a) }) }).use(pinia)
  app.mount(el)
  await flush()
  return el
}

/** A drag event carrying files, as jsdom has no DragEvent or DataTransfer of its own. */
function drag(type: string, files: File[] = []) {
  const e = new Event(type, { bubbles: true, cancelable: true })
  Object.defineProperty(e, 'dataTransfer', { value: { types: ['Files'], files, dropEffect: 'none' } })
  return e
}

beforeEach(() => {
  picks.length = 0
  fake.art = [pack]
  fake.listArtwork.mockReset().mockImplementation(async () => fake.art)
  fake.uploadPicture.mockReset()
  fake.renamePicture.mockReset()
  fake.deletePicture.mockReset()
})
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

describe('the picture picker', () => {
  it('groups your pictures apart from theme-pack artwork, with an Add picture tile', async () => {
    fake.art = [mine(), pack]
    const el = await mount()
    const heads = [...el.querySelectorAll('h4')].map((x) => x.textContent?.trim())
    expect(heads).toEqual(['Your pictures', 'From theme packs'])
    const add = el.querySelector<HTMLButtonElement>('[data-testid="picture-add"]')!
    expect(add.textContent).toContain('Add picture')
    const input = el.querySelector<HTMLInputElement>('[data-testid="picture-file"]')!
    expect(input.accept).toBe('image/jpeg,image/png,image/webp')
    const click = vi.spyOn(input, 'click').mockImplementation(() => {})
    add.click()
    expect(click).toHaveBeenCalledOnce()
    // The radios: the device's picture, the user's one and the pack's one. The Add tile is a plain button.
    expect([...el.querySelectorAll('[role="radio"]')].map((r) => r.textContent?.trim())).toEqual(['The device’s picture', 'Garden', 'Hana'])
  })

  it('outlines the field and says "Drop to add" while a file is dragged over it', async () => {
    const el = await mount()
    const zone = el.querySelector<HTMLElement>('[data-testid="picture-drop"]')!
    expect(zone.classList.contains('dragging')).toBe(false)
    zone.dispatchEvent(drag('dragenter'))
    await nextTick()
    expect(zone.classList.contains('dragging')).toBe(true)
    expect(el.querySelector('[data-testid="picture-drop-label"]')?.textContent).toContain('Drop to add')
    // Moving across a child (enter it, leave the parent) keeps the outline; leaving the field clears it.
    zone.dispatchEvent(drag('dragenter'))
    zone.dispatchEvent(drag('dragleave'))
    await nextTick()
    expect(zone.classList.contains('dragging')).toBe(true)
    zone.dispatchEvent(drag('dragleave'))
    await nextTick()
    expect(zone.classList.contains('dragging')).toBe(false)
    expect(el.querySelector('[data-testid="picture-drop-label"]')).toBeNull()
    // Text being dragged isn't a picture: no outline.
    const text = new Event('dragenter', { bubbles: true, cancelable: true })
    Object.defineProperty(text, 'dataTransfer', { value: { types: ['text/plain'], files: [] } })
    zone.dispatchEvent(text)
    await nextTick()
    expect(zone.classList.contains('dragging')).toBe(false)
  })

  it('shows the upload busy at once, then adds and picks the dropped picture', async () => {
    let done!: (p: UserPicture) => void
    fake.uploadPicture.mockImplementation(() => new Promise((r) => (done = r)))
    const el = await mount()
    const zone = el.querySelector<HTMLElement>('[data-testid="picture-drop"]')!
    const file = new File([new Uint8Array([0xff, 0xd8, 0xff, 0xe0])], 'Back garden.jpg', { type: 'image/jpeg' })
    zone.dispatchEvent(drag('dragenter', [file]))
    zone.dispatchEvent(drag('drop', [file]))
    await nextTick()
    expect(zone.classList.contains('dragging')).toBe(false)
    const add = el.querySelector('[data-testid="picture-add"]')!
    expect(add.classList.contains('is-busy')).toBe(true)
    expect(add.getAttribute('aria-busy')).toBe('true')
    expect(el.querySelector('.pending .busy-spinner')).not.toBeNull()
    expect(el.querySelector('.pending')?.textContent).toContain('Back garden')
    expect(fake.uploadPicture).toHaveBeenCalledWith(file, 'Back garden')
    done(mine({ name: 'Back garden' }))
    await flush()
    expect(add.classList.contains('is-busy')).toBe(false)
    expect(el.querySelector('.pending')).toBeNull()
    expect(picks).toEqual([`asset:${ID}`])
    expect(el.querySelector('.art-item [role="radio"]')?.getAttribute('aria-checked')).toBe('false')
    expect(el.querySelector('.art-item')?.textContent).toContain('Back garden')
    expect(el.querySelector('[role="status"]')?.textContent).toBe('Added Back garden')
  })

  it('takes an SVG drawing only on a floor plan’s field', async () => {
    fake.uploadPicture.mockResolvedValue(mine({ name: 'Ground floor' }))
    const svg = new File(['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 3"/>'], 'Ground floor.svg', { type: 'image/svg+xml' })
    // An image card's field: an SVG isn't a picture.
    let el = await mount()
    el.querySelector<HTMLElement>('[data-testid="picture-drop"]')!.dispatchEvent(drag('drop', [svg]))
    await flush()
    expect(fake.uploadPicture).not.toHaveBeenCalled()
    app!.unmount()
    // A floor plan's: it is, and goes to the upload, which draws it as a PNG first (pictures.ts).
    el = await mount(undefined, { drawings: true, noneLabel: 'No picture' })
    expect(el.querySelector<HTMLInputElement>('[data-testid="picture-file"]')!.accept).toBe('image/jpeg,image/png,image/webp,image/svg+xml,.svg')
    expect(el.querySelector('[role="radio"]')!.textContent!.trim()).toBe('No picture')
    expect(el.querySelector('.hint')!.textContent).toContain('SVG')
    el.querySelector<HTMLElement>('[data-testid="picture-drop"]')!.dispatchEvent(drag('drop', [svg]))
    await flush()
    expect(fake.uploadPicture).toHaveBeenCalledWith(svg, 'Ground floor')
  })

  it('removes a picture in use only after saying where it is shown, and clears the card’s pick', async () => {
    fake.art = [mine({ used_by: [{ kind: 'dashboard', id: 'home', title: 'Home' }] }), pack]
    fake.deletePicture.mockResolvedValue({ deleted: true, used_by: [{ kind: 'dashboard', id: 'home', title: 'Home' }] } satisfies PictureDeleteResult)
    const confirm = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true)
    const el = await mount(`asset:${ID}`)
    const more = el.querySelector<HTMLButtonElement>('.art-more')!
    expect(more.getAttribute('aria-haspopup')).toBe('menu')
    expect(more.getAttribute('aria-label')).toBe('Rename or remove Garden')

    const removeVia = async () => {
      more.click()
      await nextTick()
      const items = [...el.querySelectorAll<HTMLButtonElement>('[role="menu"] [role="menuitem"]')]
      expect(items.map((b) => b.textContent?.trim())).toEqual(['Rename', 'Remove'])
      items[1]!.click()
      await flush()
    }
    // Declined: nothing is removed.
    await removeVia()
    expect(confirm.mock.calls[0]![0]).toContain('“Garden” is shown on Home')
    expect(fake.deletePicture).not.toHaveBeenCalled()
    // Accepted: removed, with force since it's known to be in use.
    await removeVia()
    expect(fake.deletePicture).toHaveBeenCalledWith(ID, true)
    expect(picks).toEqual([null])
    expect(el.querySelector('.art-item')).toBeNull()
  })

  it('asks again when a picture became used since the list was read', async () => {
    fake.art = [mine()]
    const used = [{ kind: 'theme' as const, id: 'calm', title: 'Calm' }]
    fake.deletePicture.mockResolvedValueOnce({ deleted: false, used_by: used }).mockResolvedValueOnce({ deleted: true, used_by: used })
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true)
    const el = await mount()
    el.querySelector<HTMLButtonElement>('.art-more')!.click()
    await nextTick()
    el.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')[1]!.click()
    await flush()
    expect(confirm.mock.calls.map((c) => c[0])).toEqual(['Remove “Garden” from your pictures?', expect.stringContaining('shown on Calm')])
    expect(fake.deletePicture.mock.calls).toEqual([[ID, false], [ID, true]])
    expect(picks).toEqual([])
    expect(el.querySelector('[role="status"]')?.textContent).toBe('Removed Garden')
  })
})
