// Turning the 3D floor plan by hand: where the camera is, and what a drag, a pinch and the arrow keys
// do to it. One finger turns the house sideways and leaves up and down to the page, so a phone still
// scrolls past the card; two fingers pinch and tilt; a mouse drags both ways. The wheel scrolls the
// page, and zooms only with Ctrl or Cmd held (which is also what a trackpad pinch sends).

export interface View {
  /** Round the house, in radians: 0 looks from the bottom of the plan. */
  yaw: number
  /** Down onto it: 0 is level, a quarter turn is straight down. */
  pitch: number
  /** How close, against the whole house just fitting. */
  zoom: number
  /** What it looks at, in meters. */
  x: number
  z: number
}

export const PITCH = [0.35, 1.45] as const
export const ZOOM = [0.6, 6] as const
export const HOME = { yaw: 0.45, pitch: 0.88 } as const

const clamp = (n: number, [lo, hi]: readonly [number, number]) => Math.min(hi, Math.max(lo, n))

export function turned(v: View, dyaw: number, dpitch: number): View {
  return { ...v, yaw: v.yaw + dyaw, pitch: clamp(v.pitch + dpitch, PITCH) }
}
export const zoomed = (v: View, by: number): View => ({ ...v, zoom: clamp(v.zoom * by, ZOOM) })

/** Part of the way from one view to another, the short way round. */
export function eased(from: View, to: View, k: number): View {
  const turn = Math.atan2(Math.sin(to.yaw - from.yaw), Math.cos(to.yaw - from.yaw))
  const mix = (a: number, b: number) => a + (b - a) * k
  return { yaw: from.yaw + turn * k, pitch: mix(from.pitch, to.pitch), zoom: mix(from.zoom, to.zoom), x: mix(from.x, to.x), z: mix(from.z, to.z) }
}
export function near(a: View, b: View): boolean {
  return Math.abs(Math.sin((a.yaw - b.yaw) / 2)) < 0.002 && Math.abs(a.pitch - b.pitch) < 0.003 && Math.abs(a.zoom - b.zoom) < 0.004 && Math.hypot(a.x - b.x, a.z - b.z) < 0.01
}

/** What an arrow key, + or - does; null for any other key. */
export function keyed(v: View, key: string): View | null {
  switch (key) {
    case 'ArrowLeft':
      return turned(v, -0.2, 0)
    case 'ArrowRight':
      return turned(v, 0.2, 0)
    case 'ArrowUp':
      return turned(v, 0, 0.12)
    case 'ArrowDown':
      return turned(v, 0, -0.12)
    case '+':
    case '=':
      return zoomed(v, 1.25)
    case '-':
      return zoomed(v, 0.8)
    default:
      return null
  }
}

const SPEED = 0.008
/** A press that moves less than this is a tap. */
const SLOP = 7

/**
 * Follows pointers on `el` and reports each new view. A press on a device's button inside `el` still
 * works as a tap: the pointer is only taken over once it has moved, and the click a drag ends in is
 * swallowed. Returns what undoes it.
 */
export function followPointers(el: HTMLElement, get: () => View, set: (v: View) => void): () => void {
  const held = new Map<number, { x: number; y: number }>()
  let start: { x: number; y: number } | null = null
  let moved = false
  let gap = 0
  let mid = 0
  const pair = () => {
    const [a, b] = [...held.values()] as [{ x: number; y: number }, { x: number; y: number }]
    return { gap: Math.hypot(a.x - b.x, a.y - b.y), mid: (a.y + b.y) / 2 }
  }
  const down = (e: PointerEvent) => {
    if (e.pointerType === 'mouse' && e.button !== 0) return
    held.set(e.pointerId, { x: e.clientX, y: e.clientY })
    if (held.size === 1) {
      start = { x: e.clientX, y: e.clientY }
      moved = false
    } else if (held.size === 2) {
      moved = true
      ;({ gap, mid } = pair())
    }
  }
  const move = (e: PointerEvent) => {
    const p = held.get(e.pointerId)
    if (!p) return
    const [dx, dy] = [e.clientX - p.x, e.clientY - p.y]
    if (!moved && start && Math.hypot(e.clientX - start.x, e.clientY - start.y) < SLOP) return
    if (!moved) {
      moved = true
      // Whatever a press on a device had begun (its hold) is off: this is a drag.
      e.target?.dispatchEvent(new PointerEvent('pointercancel', { bubbles: true, pointerId: -1 }))
    }
    if (el.setPointerCapture && !el.hasPointerCapture?.(e.pointerId)) {
      try {
        el.setPointerCapture(e.pointerId)
      } catch {
        /* the pointer is already gone */
      }
    }
    p.x = e.clientX
    p.y = e.clientY
    if (held.size === 1) set(turned(get(), -dx * SPEED, e.pointerType === 'touch' ? 0 : dy * SPEED))
    else if (held.size === 2) {
      const next = pair()
      let v = get()
      if (gap > 0 && next.gap > 0) v = zoomed(v, next.gap / gap)
      set(turned(v, 0, (next.mid - mid) * SPEED * 0.7))
      ;({ gap, mid } = next)
    }
  }
  const up = (e: PointerEvent) => {
    // The one sent to a device above goes no further than here.
    if (e.pointerId === -1) return e.stopPropagation()
    if (!held.delete(e.pointerId)) return
    if (held.size === 1) moved = true
    if (!held.size) start = null
  }
  const click = (e: MouseEvent) => {
    if (!moved) return
    moved = false
    e.stopPropagation()
    e.preventDefault()
  }
  const wheel = (e: WheelEvent) => {
    if (!e.ctrlKey && !e.metaKey) return
    e.preventDefault()
    set(zoomed(get(), Math.exp(-e.deltaY * 0.004)))
  }
  el.addEventListener('pointerdown', down)
  el.addEventListener('pointermove', move)
  el.addEventListener('pointerup', up)
  el.addEventListener('pointercancel', up)
  el.addEventListener('click', click, true)
  el.addEventListener('wheel', wheel, { passive: false })
  return () => {
    el.removeEventListener('pointerdown', down)
    el.removeEventListener('pointermove', move)
    el.removeEventListener('pointerup', up)
    el.removeEventListener('pointercancel', up)
    el.removeEventListener('click', click, true)
    el.removeEventListener('wheel', wheel)
  }
}
