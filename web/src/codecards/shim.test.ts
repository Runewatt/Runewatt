// The code card frame's shim (crates/runewatt-server/src/code_card_shim.js), loaded the way the
// frame loads it but with the test hook, so its pieces can be checked here.
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { beforeAll, describe, expect, it, vi } from 'vitest'

// Outside the web app's folder, so read from disk rather than imported.
// Tests run from web/.
const shimSource = readFileSync('../crates/runewatt-server/src/code_card_shim.js', 'utf8')

/* eslint-disable @typescript-eslint/no-explicit-any */
let api: any

beforeAll(() => {
  const root: any = { __RUNEWATT_CARD_TEST__: {} }
  new Function('self', shimSource)(root)
  api = root.__RUNEWATT_CARD_TEST__.api
})

/** A stand-in for a worker's global scope: its network APIs on the scope and its prototype. */
function workerScope() {
  const proto: any = { fetch() {}, importScripts() {} }
  const scope: any = Object.create(proto)
  scope.WebSocket = class {}
  scope.XMLHttpRequest = class {}
  scope.EventSource = class {}
  scope.posted = [] as any[]
  scope.listeners = {} as Record<string, ((e: any) => void)[]>
  scope.postMessage = (m: unknown) => scope.posted.push(structuredClone(m))
  scope.addEventListener = (k: string, f: (e: any) => void) => (scope.listeners[k] ||= []).push(f)
  scope.send = (data: unknown) => scope.listeners.message.forEach((f: (e: any) => void) => f({ data }))
  return { scope, proto }
}

/** Run a card's source in a stand-in worker, as the frame does. */
function runCard(source: string) {
  const { scope, proto } = workerScope()
  new Function('self', api.workerSource(source))(scope)
  return { scope, proto }
}

describe('the worker', () => {
  it('loses its network before the card runs', () => {
    const { scope, proto } = runCard(
      'var seen = [typeof fetch, typeof WebSocket, typeof importScripts]; function card(rw) { rw.render(seen.join()) }',
    )
    for (const k of ['fetch', 'importScripts', 'WebSocket', 'XMLHttpRequest', 'EventSource']) {
      expect(scope[k], k).toBeUndefined()
    }
    expect(proto.fetch).toBeUndefined()
    scope.send({ t: 'init', states: {}, config: {}, theme: {}, size: { width: 1, height: 1 } })
    // The card's own `fetch` is the scope's: gone. (In the stand-in, free names aren't the scope's,
    // so this only shows the card ran after the removal.)
    expect(scope.posted.at(-1).t).toBe('render')
  })

  it('draws, calls and hears back through rw', async () => {
    const { scope } = runCard(`
      function card(rw) {
        const draw = () => rw.render(rw.h('button', {
          onClick: () => rw.call('light.toggle', 'light.k').then(() => rw.render('done')),
          class: 'big', style: {color: 'red'},
        }, 'Lamp ', rw.states['light.k'].state, null, false))
        rw.on(draw)
        draw()
      }`)
    scope.send({ t: 'init', states: { 'light.k': { state: 'off' } }, config: {}, theme: {}, size: { width: 1, height: 1 } })
    const tree = scope.posted.at(-1).tree
    expect(tree).toMatchObject({ tag: 'button', attrs: { class: 'big' }, style: { color: 'red' }, children: ['Lamp ', 'off'] })
    expect(tree.on.click).toBeTypeOf('number')

    scope.send({ t: 'states', changed: { 'light.k': { state: 'on' } } })
    const redrawn = scope.posted.at(-1).tree
    expect(redrawn.children).toEqual(['Lamp ', 'on'])
    // Handlers from an older drawing are forgotten.
    scope.send({ t: 'event', h: tree.on.click, detail: {} })
    expect(scope.posted.at(-1).t).toBe('render')

    scope.send({ t: 'event', h: redrawn.on.click, detail: {} })
    const call = scope.posted.at(-1)
    expect(call).toMatchObject({ t: 'call', service: 'light.toggle', target: 'light.k', data: {} })
    scope.send({ t: 'called', id: call.id, ok: true })
    await Promise.resolve()
    await Promise.resolve()
    expect(scope.posted.at(-1)).toEqual({ t: 'render', tree: 'done' })
  })

  it('says so when the card has no card function or throws', () => {
    const none = runCard('const x = 1')
    none.scope.send({ t: 'init', states: {}, config: {}, theme: {}, size: {} })
    expect(none.scope.posted.at(-1)).toEqual({ t: 'error', message: 'The card defines no function card(rw).' })
    const throws = runCard('function card() { throw new Error("nope") }')
    throws.scope.send({ t: 'init', states: {}, config: {}, theme: {}, size: {} })
    expect(throws.scope.posted.at(-1)).toEqual({ t: 'error', message: 'nope' })
  })

  it('answers pings, so a busy card can be told apart', () => {
    const { scope } = runCard('function card() {}')
    scope.send({ t: 'ping' })
    expect(scope.posted.at(-1)).toEqual({ t: 'pong' })
  })
})

describe('drawing', () => {
  const draw = (tree: unknown, host = document.createElement('main'), event = vi.fn()) => {
    api.check(tree)
    api.patchChildren(host, [tree], false, { event })
    return host
  }

  it('refuses what a card may not draw', () => {
    for (const tag of ['a', 'iframe', 'img', 'form', 'script', 'style', 'link', 'object', 'textarea', 'select']) {
      expect(() => api.check({ tag }), tag).toThrow()
    }
    for (const tag of ['use', 'image', 'foreignObject', 'script', 'a', 'animate', 'set']) {
      expect(() => api.check({ tag: 'svg', children: [{ tag }] }), tag).toThrow()
    }
    expect(() => api.check({ tag: 'input', attrs: { type: 'text' } })).toThrow(/range or a checkbox/)
    expect(() => api.check({ tag: 'input', attrs: { type: 'password' } })).toThrow()
    // An svg element name outside an svg is refused too.
    expect(() => api.check({ tag: 'circle' })).toThrow()
    const deep = (n: number): unknown => (n === 0 ? 'x' : { tag: 'div', children: [deep(n - 1)] })
    expect(() => api.check(deep(40))).toThrow(/nests/)
    expect(() => api.check({ tag: 'div', children: Array(3000).fill('x') })).toThrow(/at most/)
  })

  it('keeps only allowed attributes and loads nothing', () => {
    const host = draw({
      tag: 'div',
      attrs: { class: 'a', onclick: 'alert(1)', href: 'https://x', src: 'https://x', style: 'color:red', 'aria-label': 'Hi' },
      style: { color: 'red', backgroundImage: 'url(https://evil.example/x.png)', background: 'u\\72l(x)', fontSize: 12 },
      children: [{ tag: 'button', attrs: { formaction: 'https://x' }, children: ['Go'] }],
    })
    const div = host.firstElementChild as HTMLElement
    expect(div.getAttribute('class')).toBe('a')
    expect(div.getAttribute('aria-label')).toBe('Hi')
    for (const a of ['onclick', 'href', 'src']) expect(div.hasAttribute(a), a).toBe(false)
    expect(div.style.color).toBe('red')
    expect(div.style.backgroundImage).toBe('')
    expect(div.style.background).toBe('')
    const button = div.firstElementChild as HTMLButtonElement
    expect(button.type).toBe('button')
    expect(button.hasAttribute('formaction')).toBe(false)
    expect(button.textContent).toBe('Go')
  })

  it('draws svg in its namespace, with gradients by reference only', () => {
    const host = draw({
      tag: 'svg',
      attrs: { viewBox: '0 0 10 10' },
      children: [
        { tag: 'circle', attrs: { cx: 5, cy: 5, r: 4, fill: 'url(#g)', stroke: 'url(https://x/y)' } },
        { tag: 'text', attrs: { x: 1, y: 9 }, children: ['21°'] },
      ],
    })
    const circle = host.querySelector('circle')!
    expect(circle.namespaceURI).toBe('http://www.w3.org/2000/svg')
    expect(circle.getAttribute('fill')).toBe('url(#g)')
    expect(circle.hasAttribute('stroke')).toBe(false)
    expect(host.querySelector('text')!.textContent).toBe('21°')
  })

  it('keeps the same elements across drawings and passes events on', () => {
    const event = vi.fn()
    const host = document.createElement('main')
    draw({ tag: 'div', children: [{ tag: 'input', attrs: { type: 'range', value: 3 }, on: { input: 7 } }] }, host, event)
    const input = host.querySelector('input')!
    input.dispatchEvent(new Event('input'))
    expect(event).toHaveBeenCalledWith(input, 'input', expect.anything())
    draw({ tag: 'div', children: [{ tag: 'input', attrs: { type: 'range', value: 5 }, on: { input: 8 } }] }, host, event)
    expect(host.querySelector('input')).toBe(input)
    expect(input.value).toBe('5')
    // A kind of event the card didn't ask for isn't listened to; one it did is listened to once.
    input.dispatchEvent(new Event('input'))
    expect(event).toHaveBeenCalledTimes(2)
    draw({ tag: 'span', children: ['gone'] }, host, event)
    expect(host.querySelector('input')).toBeNull()
    expect(host.textContent).toBe('gone')
  })
})

describe('values', () => {
  it('refuses anything that loads or escapes', () => {
    for (const v of ['url(x)', 'URL ( x )', 'image-set(x)', 'u\\rl(x)', 'expression(alert(1))', 'javascript:x', '@import x']) {
      expect(api.cleanValue(v, 100), v).toBeNull()
    }
    expect(api.cleanValue('url(#grad-1)', 100)).toBe('url(#grad-1)')
    expect(api.cleanValue('linear-gradient(red, blue)', 100)).toBe('linear-gradient(red, blue)')
    expect(api.cleanValue(12, 100)).toBe('12')
    expect(api.cleanValue(Infinity, 100)).toBeNull()
    expect(api.cleanValue('x'.repeat(101), 100)).toBeNull()
    expect(api.cssName('fontSize')).toBe('font-size')
    expect(api.cssName('--rw-x')).toBe('--rw-x')
    expect(api.cssName('a:b')).toBeNull()
  })
})

describe('the server', () => {
  it('turns the compressed stream into plain states', () => {
    const states: any = {}
    let changed = api.applyCompressed(states, { a: { 'light.k': { s: 'off', a: { b: 1, c: 2 }, lc: 10 } } })
    expect(changed['light.k']).toMatchObject({ entity_id: 'light.k', state: 'off', attributes: { b: 1, c: 2 }, last_changed: 10000 })
    changed = api.applyCompressed(states, { c: { 'light.k': { '+': { s: 'on', a: { b: 3 }, lc: 11 }, '-': { a: ['c'] } } } })
    expect(states['light.k']).toMatchObject({ state: 'on', attributes: { b: 3 }, last_changed: 11000 })
    changed = api.applyCompressed(states, { r: ['light.k'] })
    expect(changed).toEqual({ 'light.k': null })
    expect(states).toEqual({})
  })

  it('sends only calls that name their entities', () => {
    expect(api.callMessage({ service: 'light.toggle', target: ['light.a', 'light.b'], data: { brightness: 3 } }).message).toEqual({
      type: 'call_service',
      domain: 'light',
      service: 'toggle',
      target: { entity_id: ['light.a', 'light.b'] },
      service_data: { brightness: 3 },
    })
    expect(api.callMessage({ service: 'light.toggle', target: { entity_id: 'light.a' } }).message.target).toEqual({ entity_id: ['light.a'] })
    for (const bad of [
      { service: 'light', target: 'light.a' },
      { service: 'light.toggle', target: { area_id: 'kitchen' } },
      { service: 'light.toggle', target: 'all' },
      { service: 'light.toggle', target: [] },
      { service: 'light.toggle', target: 'light.a', data: [1] },
      { service: 'light.toggle', target: 'light.a', data: { x: 'y'.repeat(20000) } },
    ]) {
      expect(api.callMessage(bad).error, JSON.stringify(bad).slice(0, 80)).toBeTruthy()
    }
  })
})
