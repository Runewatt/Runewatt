import { afterEach, describe, expect, it } from 'vitest'
import { createApp, defineComponent, h, nextTick, withDirectives, type App } from 'vue'
import { useBusy, vBusy } from './busy'

/** A promise and the means to settle it from outside. */
function deferred<T = void>() {
  let resolve!: (v: T) => void
  let reject!: (e: unknown) => void
  const promise = new Promise<T>((a, b) => {
    resolve = a
    reject = b
  })
  return { promise, resolve, reject }
}

describe('useBusy', () => {
  it('is busy as soon as run is called, before the work settles', async () => {
    const busy = useBusy()
    const d = deferred<number>()
    const done = busy.run('save', () => d.promise)
    expect(busy.is('save')).toBe(true)
    expect(busy.any.value).toBe(true)
    expect(busy.is('other')).toBe(false)
    d.resolve(7)
    expect(await done).toBe(7)
    expect(busy.is('save')).toBe(false)
    expect(busy.any.value).toBe(false)
  })

  it('ignores a second run under the same key while the first is running', async () => {
    const busy = useBusy()
    const d = deferred()
    let calls = 0
    const first = busy.run('go', () => (calls++, d.promise))
    const second = busy.run('go', () => (calls++, d.promise))
    expect(calls).toBe(1)
    expect(await second).toBeUndefined()
    d.resolve()
    await first
    // Once it's done, the next press runs again.
    await busy.run('go', () => void calls++)
    expect(calls).toBe(2)
  })

  it('runs different keys side by side, and the unnamed key on its own', async () => {
    const busy = useBusy()
    const a = deferred()
    const b = deferred()
    void busy.run('row:1', () => a.promise)
    void busy.run('row:2', () => b.promise)
    expect(busy.is('row:1') && busy.is('row:2')).toBe(true)
    void busy.run(() => a.promise)
    expect(busy.is()).toBe(true)
    a.resolve()
    await a.promise
    await nextTick()
    expect(busy.is('row:1')).toBe(false)
    expect(busy.is('row:2')).toBe(true)
    b.resolve()
  })

  it('clears the key when the work fails, and passes the failure on', async () => {
    const busy = useBusy()
    await expect(busy.run('x', () => Promise.reject(new Error('nope')))).rejects.toThrow('nope')
    expect(busy.is('x')).toBe(false)
    await expect(
      busy.run('y', () => {
        throw new Error('at once')
      }),
    ).rejects.toThrow('at once')
    expect(busy.is('y')).toBe(false)
  })
})

describe('v-busy', () => {
  let app: App | null = null
  afterEach(() => {
    app?.unmount()
    app = null
    document.body.innerHTML = ''
  })

  /** A button that starts slow work, the way views use it. */
  function mount() {
    const busy = useBusy()
    const d = deferred()
    let presses = 0
    const Comp = defineComponent({
      setup: () => () =>
        withDirectives(
          h('button', { class: ['btn', { 'btn-primary': busy.is('go') }], type: 'button', onClick: () => busy.run('go', () => (presses++, d.promise)) }, 'Go'),
          [[vBusy, busy.is('go')]],
        ),
    })
    const el = document.createElement('div')
    document.body.append(el)
    app = createApp(Comp)
    app.mount(el)
    return { button: el.querySelector('button')!, d, presses: () => presses }
  }

  it('shows the busy state on the next render after a press and blocks more presses', async () => {
    const { button, d, presses } = mount()
    expect(button.classList.contains('is-busy')).toBe(false)
    button.click()
    await nextTick()
    expect(button.classList.contains('is-busy')).toBe(true)
    // Kept through the element's own :class binding changing.
    expect(button.classList.contains('btn-primary')).toBe(true)
    expect(button.getAttribute('aria-busy')).toBe('true')
    expect(button.getAttribute('aria-disabled')).toBe('true')
    // Still focusable (not disabled), so a keyboard user's focus stays put.
    expect(button.disabled).toBe(false)
    button.click()
    button.click()
    expect(presses()).toBe(1)
    d.resolve()
    await d.promise
    await nextTick()
    await nextTick()
    expect(button.classList.contains('is-busy')).toBe(false)
    expect(button.hasAttribute('aria-busy')).toBe(false)
    expect(button.hasAttribute('aria-disabled')).toBe(false)
  })
})
