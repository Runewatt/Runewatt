import { ref } from 'vue'

/**
 * Moving a card with a finger or a pen. Phones don't start HTML drag and drop from a touch, so
 * the grip follows pointer events instead: the card follows the finger, the page scrolls near the
 * top and bottom edges, and a mark shows where it lands, in any section.
 */

/**
 * Where the card being moved by finger would land: a section and a place among its cards, and
 * for the mark, the card it lands beside (`by`) and which side of it.
 */
export interface FingerDrop {
  section: string
  at: number
  by?: number
  side?: 'before' | 'after' | 'above' | 'below'
}
export const fingerDrop = ref<FingerDrop | null>(null)

/**
 * The place among a grid's cards that (x, y) points at: before the card it's on or nearest to,
 * or after it past its middle (across a wide card, past its middle line). Cards fill the grid
 * densely, so their order on screen isn't their order in the page, and this goes by the card.
 * `moving` is a card that follows the finger, and is passed over.
 */
export function indexAt(grid: HTMLElement, x: number, y: number, moving?: HTMLElement): number {
  return placeAt(grid, x, y, moving).at
}

function placeAt(grid: HTMLElement, x: number, y: number, moving?: HTMLElement): Omit<FingerDrop, 'section'> {
  const cells = [...grid.querySelectorAll<HTMLElement>('[data-card-id]')]
  let best = -1
  let bestRect: DOMRect | null = null
  let bestGap = Infinity
  for (const [i, el] of cells.entries()) {
    if (el === moving) continue
    const r = el.getBoundingClientRect()
    const gap = Math.hypot(Math.max(r.left - x, 0, x - r.right), Math.max(r.top - y, 0, y - r.bottom))
    if (gap < bestGap) [best, bestRect, bestGap] = [i, r, gap]
  }
  if (!bestRect) return { at: cells.length }
  const r = bestRect
  const wide = r.width > r.height * 1.5
  const after = wide ? y > r.top + r.height / 2 : x > r.left + r.width / 2 || y > r.bottom
  return { at: after ? best + 1 : best, by: best, side: wide ? (after ? 'below' : 'above') : after ? 'after' : 'before' }
}

/** The section grid under (x, y), past the card being moved, and the place in it; null off every section. */
export function dropAtPoint(x: number, y: number, moving: HTMLElement): FingerDrop | null {
  const under = document.elementsFromPoint(x, y).find((el) => !moving.contains(el))
  const grid = under?.closest<HTMLElement>('[data-section-grid]')
  const section = grid?.dataset.sectionGrid
  return grid && section ? { section, ...placeAt(grid, x, y, moving) } : null
}

/** How far to scroll the page this frame while a finger holds a card near its top or bottom. */
export function edgeScroll(y: number, top: number, bottom: number, edge = 72, max = 14): number {
  if (y < top + edge) return -Math.ceil(max * Math.min(1, (top + edge - y) / edge))
  if (y > bottom - edge) return Math.ceil(max * Math.min(1, (y - (bottom - edge)) / edge))
  return 0
}

/**
 * Follow a finger from a grip's pointerdown until it lifts. `onDrop` gets where it landed, or
 * nothing happens if it never moved far enough to count as a drag or was cancelled.
 */
export function followFinger(
  ev: PointerEvent,
  cell: HTMLElement,
  hooks: { start: () => void; end: () => void; drop: (where: FingerDrop) => void },
) {
  const grip = ev.currentTarget as HTMLElement
  grip.setPointerCapture?.(ev.pointerId)
  const scroller = document.getElementById('main')
  const x0 = ev.clientX
  const y0 = ev.clientY
  const scroll0 = scroller?.scrollTop ?? 0
  let x = x0
  let y = y0
  let moving = false
  let frame = 0

  const place = () => {
    const dy = y - y0 + ((scroller?.scrollTop ?? 0) - scroll0)
    cell.style.transform = `translate(${x - x0}px, ${dy}px) scale(1.03)`
    fingerDrop.value = dropAtPoint(x, y, cell)
  }
  const tick = () => {
    if (scroller) {
      const r = scroller.getBoundingClientRect()
      const by = edgeScroll(y, r.top, r.bottom)
      if (by) {
        scroller.scrollTop += by
        place()
      }
    }
    frame = requestAnimationFrame(tick)
  }
  const move = (e: PointerEvent) => {
    if (e.pointerId !== ev.pointerId) return
    x = e.clientX
    y = e.clientY
    if (!moving) {
      if (Math.hypot(x - x0, y - y0) < 6) return
      moving = true
      cell.style.pointerEvents = 'none'
      cell.style.zIndex = '20'
      cell.style.transition = 'none'
      cell.style.opacity = '0.9'
      hooks.start()
      frame = requestAnimationFrame(tick)
    }
    e.preventDefault()
    place()
  }
  const finish = (e: PointerEvent) => {
    if (e.pointerId !== ev.pointerId) return
    grip.removeEventListener('pointermove', move)
    grip.removeEventListener('pointerup', finish)
    grip.removeEventListener('pointercancel', finish)
    cancelAnimationFrame(frame)
    const where = e.type === 'pointerup' && moving ? fingerDrop.value : null
    cell.style.transform = ''
    cell.style.pointerEvents = ''
    cell.style.zIndex = ''
    cell.style.transition = ''
    cell.style.opacity = ''
    fingerDrop.value = null
    if (moving) hooks.end()
    if (where) hooks.drop(where)
  }
  grip.addEventListener('pointermove', move)
  grip.addEventListener('pointerup', finish)
  grip.addEventListener('pointercancel', finish)
}
