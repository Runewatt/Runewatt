import { afterEach, describe, expect, it } from 'vitest'
import { createApp, defineComponent, h, nextTick, ref, withDirectives, type App } from 'vue'
import { vRoving } from './roving'
import { describedBy } from './describedBy'

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

function mount(c: ReturnType<typeof defineComponent>) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(c)
  app.mount(el)
  return el
}
const key = (el: Element, k: string) => el.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }))
const focused = () => document.activeElement?.textContent

const Choices = (role: 'radiogroup' | 'tablist', item: 'radio' | 'tab') =>
  defineComponent({
    setup() {
      const pick = ref('Warm')
      const opts = ['Cool', 'Warm', 'Off', 'Eco']
      const attr = item === 'radio' ? 'aria-checked' : 'aria-selected'
      return () =>
        withDirectives(
          h('div', { role }, opts.map((o) => h('button', { role: item, [attr]: String(pick.value === o), disabled: o === 'Off', onClick: () => (pick.value = o) }, o))),
          [[vRoving]],
        )
    },
  })

describe('arrow keys in a group of choices', () => {
  it('enters a radio group on its choice, and the arrows move and choose', async () => {
    const el = mount(Choices('radiogroup', 'radio'))
    const radios = [...el.querySelectorAll<HTMLElement>('[role=radio]')]
    expect(radios.map((r) => r.getAttribute('tabindex'))).toEqual(['-1', '0', null, '-1'])
    radios[1]!.focus()
    key(radios[1]!, 'ArrowDown')
    await nextTick()
    // Off is disabled: skipped.
    expect(focused()).toBe('Eco')
    expect(radios[3]!.getAttribute('aria-checked')).toBe('true')
    await nextTick()
    expect(radios[3]!.getAttribute('tabindex')).toBe('0')
    expect(radios[1]!.getAttribute('tabindex')).toBe('-1')
    key(document.activeElement!, 'ArrowRight')
    await nextTick()
    expect(focused()).toBe('Cool') // wraps around
    key(document.activeElement!, 'End')
    await nextTick()
    expect(focused()).toBe('Eco')
    key(document.activeElement!, 'Home')
    await nextTick()
    expect(focused()).toBe('Cool')
  })

  it('in tabs, left and right move and choose; up and down are left to the page', async () => {
    const el = mount(Choices('tablist', 'tab'))
    const tabs = [...el.querySelectorAll<HTMLElement>('[role=tab]')]
    tabs[1]!.focus()
    expect(key(tabs[1]!, 'ArrowDown')).toBe(true) // not prevented
    expect(focused()).toBe('Warm')
    key(tabs[1]!, 'ArrowLeft')
    await nextTick()
    expect(focused()).toBe('Cool')
    expect(tabs[0]!.getAttribute('aria-selected')).toBe('true')
  })

  it('a menu takes focus on its first item, and the arrows only move', async () => {
    let clicks = 0
    const el = mount(
      defineComponent({
        setup: () => () =>
          withDirectives(h('div', { role: 'menu' }, ['Share', 'Duplicate', 'Delete'].map((o) => h('button', { role: 'menuitem', onClick: () => clicks++ }, o))), [[vRoving]]),
      }),
    )
    expect(focused()).toBe('Share')
    key(el.querySelector('[role=menu]')!, 'ArrowUp')
    expect(focused()).toBe('Delete')
    expect(clicks).toBe(0)
  })
})

it('with .manual, the arrows only move, for choices that act on the house', async () => {
  const picked: string[] = []
  const el = mount(
    defineComponent({
      setup: () => () =>
        withDirectives(h('div', { role: 'radiogroup' }, ['Home', 'Away', 'Night'].map((o, i) => h('button', { role: 'radio', 'aria-checked': String(i === 0), onClick: () => picked.push(o) }, o))), [[vRoving, undefined, undefined, { manual: true }]]),
    }),
  )
  const first = el.querySelector<HTMLElement>('[role=radio]')!
  first.focus()
  key(first, 'ArrowRight')
  key(document.activeElement!, 'ArrowRight')
  expect(focused()).toBe('Night')
  expect(picked).toEqual([])
})

describe('describedBy', () => {
  it('lists the messages shown, or nothing', () => {
    expect(describedBy('a-help', false, undefined, 'a-err')).toBe('a-help a-err')
    expect(describedBy(false, null)).toBeUndefined()
  })
})

describe('in every page', () => {
  const files = import.meta.glob(['../**/*.vue', '!../dev/**'], { eager: true, query: '?raw', import: 'default' }) as Record<string, string>

  it('every tab list, radio group and menu takes the arrow keys', () => {
    const missing: string[] = []
    for (const [path, src] of Object.entries(files)) {
      for (const m of src.matchAll(/<[a-z][\w-]*\b[^>]*\brole="(tablist|radiogroup|menu)"[^>]*>/g)) {
        if (!/\bv-roving\b/.test(m[0])) missing.push(`${path}:${src.slice(0, m.index).split('\n').length}`)
      }
    }
    expect(Object.keys(files).length).toBeGreaterThan(100)
    expect(missing).toEqual([])
  })

  it('every field marked invalid says why', () => {
    const silent: string[] = []
    for (const [path, src] of Object.entries(files)) {
      for (const m of src.matchAll(/<(input|textarea|select)\b(?:=>|[^>])*aria-invalid(?:=>|[^>])*>/g)) {
        if (!/aria-describedby/.test(m[0])) silent.push(`${path}:${src.slice(0, m.index).split('\n').length}`)
      }
    }
    expect(silent).toEqual([])
  })
})
