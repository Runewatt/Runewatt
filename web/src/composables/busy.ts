import { computed, reactive, type ComputedRef, type Directive } from 'vue'

// Every control that starts work on the server answers on the same frame it's pressed: it shows a spinner in place
// of its label, keeps its size, says it's busy to a screen reader and ignores more presses until the work ends.
//
//   const busy = useBusy()
//   <button class="btn" v-busy="busy.is('save')" @click="busy.run('save', save)">Save</button>
//
// `run` marks the key busy before it starts the work (so the page redraws with the spinner before any reply), runs
// the work at most once at a time per key (a second press while it runs does nothing), and clears the key when the
// work ends, whether it worked or threw. Keys are per row where a list has the same button on each row
// (`busy.run(`remove:${id}`, …)`). The spinner itself is CSS (styles/base.css, `.is-busy`), drawn in the control's
// own text color, so it follows every theme.

export type BusyKey = string | number

export interface Busy {
  /** Whether work under `key` (or the unnamed key) is running. */
  is(key?: BusyKey): boolean
  /** Whether any work is running. */
  readonly any: ComputedRef<boolean>
  /**
   * Run `work` under `key` unless work under it is running already; then it's skipped and gives undefined.
   * The key is busy from this call (before `work` starts) until `work` settles. A throw from `work` is rethrown.
   */
  run<T>(key: BusyKey, work: () => T | Promise<T>): Promise<T | undefined>
  run<T>(work: () => T | Promise<T>): Promise<T | undefined>
}

export function useBusy(): Busy {
  const keys = reactive(new Set<string>())
  const any = computed(() => keys.size > 0)
  function run<T>(a: BusyKey | (() => T | Promise<T>), b?: () => T | Promise<T>): Promise<T | undefined> {
    const key = typeof a === 'function' ? '' : String(a)
    const work = (typeof a === 'function' ? a : b)!
    if (keys.has(key)) return Promise.resolve(undefined)
    keys.add(key)
    let result: T | Promise<T>
    try {
      result = work()
    } catch (e) {
      keys.delete(key)
      return Promise.reject(e)
    }
    return Promise.resolve(result).finally(() => keys.delete(key))
  }
  return { is: (key: BusyKey = '') => keys.has(String(key)), any, run }
}

// `v-busy="flag"` on a button (or a link, or anything pressable): while the flag is true it gets the `is-busy`
// class (the spinner), aria-busy and aria-disabled, and presses on it are stopped before its own click handler.
// It uses aria-disabled rather than `disabled` so a keyboard user's focus stays on the control while it works
// (a disabled control drops focus to the page), and it leaves the control's own `disabled` binding alone.

type State = { busy: boolean; block: (e: Event) => void }
const states = new WeakMap<HTMLElement, State>()

/** Idempotent: a `:class` or attribute binding on the element may have rewritten what was set, so set it all again. */
function apply(el: HTMLElement, busy: boolean) {
  const s = states.get(el)
  if (!s) return
  const was = s.busy
  s.busy = busy
  if (el.classList.contains('is-busy') !== busy) el.classList.toggle('is-busy', busy)
  if (busy) {
    if (el.getAttribute('aria-busy') !== 'true') el.setAttribute('aria-busy', 'true')
    if (el.getAttribute('aria-disabled') !== 'true') el.setAttribute('aria-disabled', 'true')
  } else if (was) {
    el.removeAttribute('aria-busy')
    el.removeAttribute('aria-disabled')
  }
}

export const vBusy: Directive<HTMLElement, boolean | undefined> = {
  // Before the element's own listeners are added, so this one runs first and can stop a press.
  created(el) {
    const s: State = {
      busy: false,
      block: (e: Event) => {
        if (!s.busy) return
        e.preventDefault()
        e.stopImmediatePropagation()
      },
    }
    states.set(el, s)
    el.addEventListener('click', s.block, true)
  },
  mounted(el, { value }) {
    apply(el, !!value)
  },
  updated(el, { value }) {
    apply(el, !!value)
  },
  beforeUnmount(el) {
    const s = states.get(el)
    if (s) el.removeEventListener('click', s.block, true)
    states.delete(el)
  },
}
