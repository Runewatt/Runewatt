import { afterEach, beforeEach, expect, it, vi, type Mock } from 'vitest'
import { createApp, h, nextTick, reactive, type App } from 'vue'
import CameraPlayer from './CameraPlayer.vue'
const mock = vi.hoisted(() => ({ store: {} as Record<string, unknown>, rtc: vi.fn(), socket: vi.fn() }))
vi.mock('@/stores/hass', () => ({ useHass: () => mock.store }))
vi.mock('@/camera/stream', async original => ({ ...await original<object>(), playWebRtc: mock.rtc, playWebSocket: mock.socket }))
vi.mock('./Icon.vue', () => ({ default: { template: '<span />' } }))
const originalCreate = URL.createObjectURL, originalRevoke = URL.revokeObjectURL
let app: App | undefined, fetcher: ReturnType<typeof vi.fn>, revoke: Mock<(url: string) => void>
beforeEach(() => {
  vi.useFakeTimers(); vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
  revoke = vi.fn<(url: string) => void>(); URL.createObjectURL = vi.fn().mockReturnValue('blob:frame'); URL.revokeObjectURL = revoke
  fetcher = vi.fn().mockResolvedValue({ ok: true, status: 200, blob: async () => new Blob(['picture'], { type: 'image/png' }) }); vi.stubGlobal('fetch', fetcher)
  mock.rtc.mockReset(); mock.socket.mockReset()
  mock.store = reactive({ offline: false, entities: { 'camera.one': { state: 'idle', attributes: { friendly_name: 'Porch' } }, 'camera.two': { state: 'idle', attributes: { friendly_name: 'Garage' } } }, httpSession: () => ({ baseUrl: 'https://home.test' }), conn: { sendMessagePromise: vi.fn().mockImplementation((v: { entity_id: string }) => Promise.resolve({ entity_id: v.entity_id, snapshot_only: true, webrtc: true, expires_at: Date.now() / 1000 + 300, snapshot_path: `/api/camera_proxy/${v.entity_id}?token=signed`, stream_path: '/stream', status: { state: 'idle' }, params: null })) } })
})
afterEach(() => { app?.unmount(); document.body.innerHTML = ''; URL.createObjectURL = originalCreate; URL.revokeObjectURL = originalRevoke; vi.unstubAllGlobals(); vi.restoreAllMocks(); vi.useRealTimers() })
async function flush() { await nextTick(); await vi.advanceTimersByTimeAsync(0); await nextTick() }
async function mount() { const props = reactive({ entityId: 'camera.one', live: true }); const el = document.createElement('div'); document.body.appendChild(el); app = createApp({ render: () => h(CameraPlayer, props) }); app.mount(el); await flush(); return { props, el } }
it('uses signed snapshots immediately for still-frame cameras without trying video transports', async () => {
  const { el } = await mount()
  expect(mock.rtc).not.toHaveBeenCalled(); expect(mock.socket).not.toHaveBeenCalled()
  expect(fetcher).toHaveBeenCalledWith('https://home.test/api/camera_proxy/camera.one?token=signed', { cache: 'no-store' })
  expect(el.querySelector('img')?.getAttribute('src')).toBe('blob:frame')
  await vi.advanceTimersByTimeAsync(2000); expect(fetcher).toHaveBeenCalledTimes(2)
})
it('clears an old snapshot and stops polling when camera access is revoked', async () => {
  const { el } = await mount(); fetcher.mockResolvedValue({ ok: false, status: 403 })
  await vi.advanceTimersByTimeAsync(2000); await nextTick()
  expect(el.querySelector('img')).toBeNull(); expect(revoke).toHaveBeenCalledWith('blob:frame')
  expect(el.textContent).toContain('Camera access is no longer available')
  await vi.advanceTimersByTimeAsync(60_000); expect(fetcher).toHaveBeenCalledTimes(2)
})
it('ignores a late missing-picture response after switching cameras', async () => {
  let resolve!: (value: unknown) => void
  fetcher.mockReturnValueOnce(new Promise(r => { resolve = r }))
  const { el, props } = await mount(); props.entityId = 'camera.two'; await flush()
  expect(el.querySelector('img')?.getAttribute('src')).toBe('blob:frame')
  resolve({ ok: false, status: 404 }); await flush()
  expect(el.querySelector('img')?.getAttribute('src')).toBe('blob:frame')
  expect(el.textContent).not.toContain('cannot')
  await vi.advanceTimersByTimeAsync(2000); expect(fetcher).toHaveBeenCalledTimes(3)
})
it('clears removed cameras and resumes when their entity returns', async () => {
  const { el } = await mount()
  const entities = mock.store.entities as Record<string, unknown>
  delete entities['camera.one']; await flush()
  expect(el.querySelector('img')).toBeNull(); expect(revoke).toHaveBeenCalledWith('blob:frame')
  await vi.advanceTimersByTimeAsync(10_000); expect(fetcher).toHaveBeenCalledTimes(1)
  entities['camera.one'] = { state: 'idle', attributes: { friendly_name: 'Porch' } }; await flush()
  expect(fetcher).toHaveBeenCalledTimes(2); expect(el.querySelector('img')).not.toBeNull()
})
