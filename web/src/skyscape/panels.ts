// The panels the sky plays against (dashboard cards, tiles, settings sections): their places on
// screen, packed for the GPU each frame. Water beads on their tops, snow piles there, drops run
// down their sides, and they cast shadows into the scene.

/** What counts as a panel. One inside another is left to the outer one. */
export const PANEL_SELECTOR = '.dcard, .tile, .card, .panel, [data-sky-panel]'

/** The most panels drawn at once: the largest on screen win. */
export const MAX_PANELS = 96
/** Floats per panel: x, y, width, height, corner radius, seed, 0, 0. */
export const PANEL_FLOATS = 8

export interface PanelRect {
  x: number
  y: number
  w: number
  h: number
  radius: number
  seed: number
}

/**
 * The panels to draw, from rects on a `vw` x `vh` screen: big enough to carry water (no chips
 * or icons), on screen or close to it (drops fall below a panel), the largest first when there
 * are too many, and laid out into `out`. Returns how many there are.
 */
export function packPanels(rects: PanelRect[], vw: number, vh: number, out: Float32Array): number {
  const seen = rects.filter((r) => r.w >= 48 && r.h >= 28 && r.x < vw + 16 && r.x + r.w > -16 && r.y < vh + 8 && r.y + r.h > -200)
  const keep = seen.length > MAX_PANELS ? [...seen].sort((a, b) => b.w * b.h - a.w * a.h).slice(0, MAX_PANELS) : seen
  const n = Math.min(keep.length, Math.floor(out.length / PANEL_FLOATS))
  for (let i = 0; i < n; i++) {
    const r = keep[i]!
    out.set([r.x, r.y, r.w, r.h, Math.min(r.radius, r.w / 2, r.h / 2), r.seed, 0, 0], i * PANEL_FLOATS)
  }
  return n
}

/** A CSS `border-top-left-radius` ("12px", "12px 8px", "50%") as px, for a box `w` wide. */
export function radiusPx(css: string, w: number): number {
  const first = css.trim().split(/\s+/)[0] ?? '0'
  const n = parseFloat(first)
  if (!Number.isFinite(n)) return 0
  return first.endsWith('%') ? (n / 100) * w : n
}

/**
 * Watches the page for panels and reads where they are. Reading rects is all it does in a frame
 * (no style or layout writes), so it never forces extra layout; the list of elements is found
 * again only when the page changes.
 */
export class PanelWatcher {
  private els: Element[] = []
  private dirty = true
  private observer: MutationObserver | null = null
  private seeds = new WeakMap<Element, number>()
  private radii = new WeakMap<Element, number>()
  private rects: PanelRect[] = []

  start() {
    this.observer = new MutationObserver(() => (this.dirty = true))
    this.observer.observe(document.body, { childList: true, subtree: true })
  }

  stop() {
    this.observer?.disconnect()
    this.observer = null
    this.els = []
  }

  /** The panels' rects now. */
  read(): PanelRect[] {
    if (this.dirty) {
      this.dirty = false
      const all = [...document.querySelectorAll(PANEL_SELECTOR)]
      this.els = all.filter((el) => !el.parentElement?.closest(PANEL_SELECTOR) && !el.closest('[aria-hidden="true"], dialog, .sheet'))
    }
    this.rects.length = 0
    for (const el of this.els) {
      const r = el.getBoundingClientRect()
      if (r.width === 0 || r.height === 0) continue
      let seed = this.seeds.get(el)
      if (seed === undefined) {
        seed = Math.random() * 1000
        this.seeds.set(el, seed)
      }
      let radius = this.radii.get(el)
      if (radius === undefined) {
        radius = radiusPx(getComputedStyle(el).borderTopLeftRadius, r.width)
        this.radii.set(el, radius)
      }
      this.rects.push({ x: r.left, y: r.top, w: r.width, h: r.height, radius, seed })
    }
    return this.rects
  }

  /** Forget the corner radii read so far (the theme changed). */
  restyled() {
    this.radii = new WeakMap()
  }
}
