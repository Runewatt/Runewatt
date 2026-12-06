import type { Directive } from 'vue'

// Arrow keys for a group of choices, the way a screen-reader or keyboard user expects them: `v-roving` on a
// role="tablist", "radiogroup" or "menu". Tab enters the group once, on the chosen item; the arrow keys (and Home
// and End) move between its items. In tabs and radio buttons the choice follows the arrow keys, as it does for
// native radio buttons; in a menu they only move, and the menu's first item takes focus when it opens.
// `v-roving.manual` is for choices that act on the house (a thermostat's mode, the home's mode): the arrows only move,
// and Space or Enter chooses, so passing over Away or Off on the way to another doesn't set it.

const ITEM = '[role="tab"],[role="radio"],[role="menuitem"],[role="menuitemradio"],[role="menuitemcheckbox"]'
const GROUP = '[role="tablist"],[role="radiogroup"],[role="menu"]'

type State = { observer: MutationObserver; onKey: (e: KeyboardEvent) => void }
const states = new WeakMap<HTMLElement, State>()

/** The group's own items (not those of a group inside it) that can be chosen. */
function items(group: HTMLElement): HTMLElement[] {
  return [...group.querySelectorAll<HTMLElement>(ITEM)].filter(
    (el) => el.closest(GROUP) === group && !el.hasAttribute('disabled') && el.getAttribute('aria-disabled') !== 'true',
  )
}

const chosen = (el: HTMLElement) => el.getAttribute('aria-selected') === 'true' || el.getAttribute('aria-checked') === 'true'

/** Only the chosen item (or the first, when none is) is in the Tab order. */
function setTabStops(group: HTMLElement) {
  const all = items(group)
  const stop = group.getAttribute('role') === 'menu' ? null : (all.find(chosen) ?? all[0])
  for (const el of all) {
    const want = el === stop ? '0' : '-1'
    if (el.getAttribute('tabindex') !== want) el.setAttribute('tabindex', want)
  }
}

function keyStep(group: HTMLElement, key: string): number | 'first' | 'last' | null {
  const rtl = getComputedStyle(group).direction === 'rtl'
  const role = group.getAttribute('role')
  if (key === 'Home') return 'first'
  if (key === 'End') return 'last'
  if (key === 'ArrowRight') return rtl ? -1 : 1
  if (key === 'ArrowLeft') return rtl ? 1 : -1
  // Tabs sit in a row: up and down are left to scroll the page.
  if (role === 'tablist') return null
  if (key === 'ArrowDown') return 1
  if (key === 'ArrowUp') return -1
  return null
}

export const vRoving: Directive<HTMLElement> = {
  mounted(group, binding) {
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey || e.ctrlKey || e.metaKey) return
      const step = keyStep(group, e.key)
      if (step === null) return
      const all = items(group)
      const at = all.indexOf(document.activeElement as HTMLElement)
      if (at < 0 || !all.length) return
      e.preventDefault()
      const next = step === 'first' ? 0 : step === 'last' ? all.length - 1 : (at + step + all.length) % all.length
      const el = all[next]!
      el.focus()
      if (!binding.modifiers.manual && group.getAttribute('role') !== 'menu' && !chosen(el)) el.click()
    }
    group.addEventListener('keydown', onKey)
    const observer = new MutationObserver(() => setTabStops(group))
    observer.observe(group, { subtree: true, childList: true, attributes: true, attributeFilter: ['aria-selected', 'aria-checked', 'disabled', 'aria-disabled'] })
    states.set(group, { observer, onKey })
    setTabStops(group)
    if (group.getAttribute('role') === 'menu') items(group)[0]?.focus()
  },
  updated(group) {
    setTabStops(group)
  },
  beforeUnmount(group) {
    const s = states.get(group)
    if (!s) return
    s.observer.disconnect()
    group.removeEventListener('keydown', s.onKey)
    states.delete(group)
  },
}
