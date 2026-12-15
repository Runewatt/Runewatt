// Runs the skyscape: decides when to draw (and how often, and how sharp), keeps the state that
// builds up between frames (wet and snowy panel tops, drifting clouds, lightning), and packs the
// scene into the renderer's uniform block.
import { MAX_PANELS, PANEL_FLOATS, PanelWatcher, packPanels } from './panels'
import { UNIFORM_VEC4S, type SkyRenderer } from './renderer'
import { buildScene, clamp, envelope, flashLevel, fov, horizonAt, linear, nextFlash, project, settledCover, smoothstep, stepCover, transmittance, type Cover, type Flash, type Scene } from './scene'
import { toVector } from './sky'
import type { SkyWeather } from './weather'

export interface SkyInputs {
  lat: number
  lon: number
  /** The moment to draw, in Unix ms (now, or a previewed hour). */
  time: number
  weather: SkyWeather
  /** A preview is showing: weather builds up faster, so it can be seen. */
  preview: boolean
  /** The theme's backdrop colors: night tint, brightest, land. */
  colors: string[]
}

/** How bright the scene is shown, before it's fitted into the theme's band: a clear noon sky lands near the top of it. */
const EXPOSURE = 0.8
/** Frames per second, by how much is moving. */
const FPS = { busy: 30, calm: 12, lowBusy: 20, lowCalm: 6 }
/** The half-resolution scene (clouds) is redrawn at most this often. */
const SCENE_FPS = 15
/** In still mode (reduced motion), the sky is redrawn this often, in seconds, to follow the hour. */
const STILL_EVERY = 60
/** How fast clouds drift for the wind, in noise units per (m/s · s): faster than life, so it shows. */
const DRIFT = 0.0006

/** Pure: the uniform block for `s`, in the order of `struct U` (shaders.ts). */
export function packUniforms(
  out: Float32Array,
  s: Scene,
  o: {
    px: [number, number]
    css: [number, number]
    seconds: number
    frame: number
    still: boolean
    flash: { level: number; x: number; seed: number }
    drift: [number, number, number]
    cover: Cover
    panels: number
    band: { min: number; max: number }
    headroom: number
    night: [number, number, number]
    land: [number, number, number]
    /** The real land around the home is in the renderer's skyline (else the hills are made up). */
    realLand?: boolean
  },
): Float32Array {
  const [cw, ch] = o.css
  const { tanH, tanV } = fov(cw / Math.max(ch, 1))
  const cam = s.camera
  const w = s.weather
  // Sunlight through the air; it still lights the clouds a little after it sets below the hills.
  const sunLight = smoothstep(-4, 0.3, s.sun.elevation)
  const sunCol = transmittance(Math.max(s.sun.elevation, 0.3))
  const moonCol = transmittance(Math.max(s.moon.elevation, 0.3)).map((c) => c * s.moonLit * smoothstep(-2, 1, s.moon.elevation))
  const at = project(s.sunDir, cam, tanH, tanV)
  const st = s.stars
  const v = [
    o.px[0], o.px[1], cw, ch,
    o.seconds, o.frame, o.px[0] / Math.max(cw, 1), o.still ? 1 : 0,
    ...cam.forward, tanH,
    ...cam.right, tanV,
    ...cam.up, EXPOSURE * s.brighten,
    ...s.sunDir, sunLight,
    ...s.moonDir, s.moonLit,
    ...sunCol, s.glint,
    ...moonCol, s.night,
    st[0]!, st[1]!, st[2]!, 0,
    st[3]!, st[4]!, st[5]!, 0,
    st[6]!, st[7]!, st[8]!, 0,
    w.cloud, w.rain, w.snow, w.fog,
    o.flash.level, o.flash.x, s.windAcross, o.flash.seed,
    o.drift[0], o.drift[1], w.thunder, o.drift[2],
    o.cover.wet, o.cover.snow, s.rainbow, o.panels,
    s.shadow.dx, s.shadow.dy, s.shadow.strength, s.shadow.blur,
    o.band.min, o.band.max, o.headroom, 0,
    ...o.night, 0,
    ...o.land, 0,
    at ? at[0] * cw : -1e4, at ? at[1] * ch : -1e4, o.realLand ? 1 : 0, horizonAt(cw / Math.max(ch, 1)) * ch,
  ]
  out.set(v)
  return out
}

/** Angle between two unit vectors, in degrees. */
const apart = (a: number[], b: number[]) => (Math.acos(clamp(a[0]! * b[0]! + a[1]! * b[1]! + a[2]! * b[2]!, -1, 1)) * 180) / Math.PI

export class SkyDriver {
  private uniforms = new Float32Array(UNIFORM_VEC4S * 4)
  private panelData = new Float32Array(MAX_PANELS * PANEL_FLOATS)
  private watcher = new PanelWatcher()
  private raf = 0
  private timer = 0
  private running = false
  private frame = 0
  private last = 0
  private lastDraw = -1e9
  /** When the page last scrolled (seconds, on the animation clock). */
  private scrolledAt = -1e9
  private lastScene = -1e9
  private lastLut: { sun: number[]; moon: number[]; lit: number } | null = null
  private cover: Cover | null = null
  private drift: [number, number, number] = [0, 0, 0]
  private flash: Flash | null = null
  private dirty = true
  private still: boolean
  private lowPower = false
  private reduced: MediaQueryList
  private cssW = 0
  private cssH = 0
  private scale = 1
  private bandKey = ''
  private band = { min: 0, max: 1 }
  private night: [number, number, number] = [0, 0, 0]
  private land: [number, number, number] = [0, 0, 0]
  private realLand = false

  constructor(
    private renderer: SkyRenderer,
    private canvas: HTMLCanvasElement,
    private inputs: () => SkyInputs,
    private onLost: () => void,
  ) {
    this.reduced = matchMedia('(prefers-reduced-motion: reduce)')
    this.still = this.reduced.matches
  }

  get isStill() {
    return this.still
  }

  start() {
    if (this.running) return
    this.running = true
    this.watcher.start()
    document.addEventListener('visibilitychange', this.onVisible)
    window.addEventListener('resize', this.poke)
    // Any scroller on the page, not just the window: panels move with all of them.
    document.addEventListener('scroll', this.onScroll, { capture: true, passive: true })
    this.reduced.addEventListener('change', this.onMotion)
    void this.watchBattery()
    this.schedule()
  }

  stop() {
    this.running = false
    cancelAnimationFrame(this.raf)
    clearTimeout(this.timer)
    this.watcher.stop()
    document.removeEventListener('visibilitychange', this.onVisible)
    window.removeEventListener('resize', this.poke)
    document.removeEventListener('scroll', this.onScroll, { capture: true })
    this.reduced.removeEventListener('change', this.onMotion)
  }

  /** Something changed (weather, preview, theme, size): draw it at the next chance. */
  readonly poke = () => {
    this.dirty = true
    if (this.still) this.schedule()
  }

  /** The land around the home, as `runewatt/geo/skyline` gives it (null: made-up hills). */
  setSkyline(heights: Float32Array | null) {
    if (heights) this.renderer.setSkyline(heights)
    this.realLand = !!heights
    this.poke()
  }

  /** The theme changed: corner radii may have too. */
  restyled() {
    this.watcher.restyled()
    this.poke()
  }

  private onVisible = () => {
    if (document.hidden) {
      cancelAnimationFrame(this.raf)
      clearTimeout(this.timer)
    } else {
      // Back after a while: catch up at once rather than animating what was missed.
      this.last = 0
      this.dirty = true
      this.schedule()
    }
  }

  /** While the page scrolls, panels' shadows and wet tops must keep up with them: draw every frame. */
  private onScroll = () => {
    this.scrolledAt = performance.now() / 1000
    if (this.still) this.poke()
  }

  private onMotion = () => {
    this.still = this.reduced.matches
    this.poke()
    this.schedule()
  }

  private async watchBattery() {
    const nav = navigator as Navigator & { getBattery?: () => Promise<EventTarget & { charging: boolean; level: number }> }
    try {
      const b = await nav.getBattery?.()
      if (!b) return
      const update = () => {
        // On battery and getting low: fewer, smaller frames. Plugged-in wall tablets aren't.
        const low = !b.charging && b.level < 0.5
        if (low !== this.lowPower) {
          this.lowPower = low
          this.poke()
        }
      }
      update()
      b.addEventListener('chargingchange', update)
      b.addEventListener('levelchange', update)
    } catch {
      // No battery to read.
    }
  }

  private schedule() {
    if (!this.running || document.hidden) return
    cancelAnimationFrame(this.raf)
    clearTimeout(this.timer)
    // Moving: every animation frame (thinned out in tick). Still: one now, then one a minute.
    this.raf = requestAnimationFrame(this.tick)
  }

  private tick = (ms: number) => {
    if (!this.running) return
    if (!this.renderer.ok) {
      this.stop()
      this.onLost()
      return
    }
    const now = ms / 1000
    const input = this.inputs()
    const w = input.weather
    const busy = w.rain > 0.01 || w.snow > 0.01 || w.thunder > 0.01 || (this.cover?.wet ?? 0) > 0.05
    const fps = this.lowPower ? (busy ? FPS.lowBusy : FPS.lowCalm) : busy ? FPS.busy : FPS.calm
    if (!this.still) this.raf = requestAnimationFrame(this.tick)
    else {
      this.timer = window.setTimeout(() => this.schedule(), STILL_EVERY * 1000)
      this.dirty = true
    }
    // Skip frames to keep to the rate (with a little slack for timer jitter), except while
    // scrolling: then the panels move every frame, and shadows drawn less often trail behind them.
    const scrolling = now - this.scrolledAt < 0.25
    if (!this.dirty && !scrolling && now - this.lastDraw < 1 / fps - 0.004) return
    this.draw(now, input)
  }

  private draw(now: number, input: SkyInputs) {
    const dt = this.last ? clamp(now - this.last, 0, 0.25) : 0
    this.last = now
    this.lastDraw = now
    this.frame++
    const forced = this.dirty
    this.dirty = false

    // Size: device pixels, capped (the sky is soft; past 1.5x nobody sees the difference).
    // The canvas's own size, not the window's: the window counts the scrollbar, the canvas doesn't,
    // and panels' places would drift by the scrollbar's width across the screen.
    const box = this.canvas.getBoundingClientRect()
    const cssW = box.width || window.innerWidth
    const cssH = box.height || window.innerHeight
    const dpr = window.devicePixelRatio || 1
    const scale = Math.min(dpr, this.lowPower ? 1 : 1.5)
    if (cssW !== this.cssW || cssH !== this.cssH || scale !== this.scale) {
      this.cssW = cssW
      this.cssH = cssH
      this.scale = scale
      const pw = Math.max(1, Math.round(cssW * scale))
      const ph = Math.max(1, Math.round(cssH * scale))
      this.canvas.width = pw
      this.canvas.height = ph
      this.renderer.resize(pw, ph)
      this.lastScene = -1e9
    }

    const key = input.colors.join(',')
    if (key !== this.bandKey) {
      this.bandKey = key
      this.band = envelope(input.colors)
      this.night = input.colors[0] ? linear(input.colors[0]) : [0, 0, 0]
      this.land = input.colors[2] ? linear(input.colors[2]) : [0.004, 0.005, 0.008]
    }

    const scene = buildScene({ time: input.time, lat: input.lat, lon: input.lon, weather: input.weather })
    const w = scene.weather

    // Wet and snowy tops: settled at once the first time (and when still), built up after that.
    if (!this.cover || this.still) this.cover = settledCover(w)
    else this.cover = stepCover(this.cover, w, dt * (input.preview ? 4 : 1))

    // Clouds drift with the wind (moving the pattern is subtracting from where it's sampled).
    if (!this.still) {
      const toward = toVector({ elevation: 0, azimuth: w.windFrom + 180 })
      const k = DRIFT * Math.max(w.wind, 0.5) * dt
      this.drift[0] -= toward[0] * k
      this.drift[1] -= toward[2] * k
      this.drift[2] -= toward[0] * k * 0.6
      // Keep them small so float precision holds all day (the noise tiles every 256 units).
      for (let i = 0; i < 3; i++) this.drift[i] = ((this.drift[i]! % 256) + 256) % 256
    }

    // Lightning.
    let flash = { level: 0, x: 0, seed: 0 }
    if (!this.still && w.thunder > 0.02) {
      if (!this.flash) this.flash = nextFlash(now, w.thunder, Math.random)
      if (this.flash && now >= this.flash.at) {
        const t = now - this.flash.at
        flash = { level: flashLevel(t, this.flash.seed), x: this.flash.x, seed: this.flash.seed }
        if (t > 0.9) this.flash = nextFlash(now, w.thunder, Math.random)
      }
    } else this.flash = null

    // The clear-sky table: redone when the sun or moon has moved a little.
    const l = this.lastLut
    const lut = !l || apart(l.sun, scene.sunDir) > 0.05 || apart(l.moon, scene.moonDir) > 0.2 || Math.abs(l.lit - scene.moonLit) > 0.01
    if (lut) this.lastLut = { sun: scene.sunDir, moon: scene.moonDir, lit: scene.moonLit }
    const sceneDue = forced || lut || flash.level > 0 || now - this.lastScene >= 1 / SCENE_FPS - 0.004
    if (sceneDue) this.lastScene = now

    const count = packPanels(this.watcher.read(), cssW, cssH, this.panelData)
    packUniforms(this.uniforms, scene, {
      px: [this.canvas.width, this.canvas.height],
      css: [cssW, cssH],
      // Keep the clock small, for the shaders' float precision.
      seconds: now % 3600,
      frame: this.frame,
      still: this.still,
      flash,
      drift: this.drift,
      cover: this.cover,
      panels: count,
      band: this.band,
      headroom: this.renderer.hdr ? 2.5 : 1,
      realLand: this.realLand,
      night: this.night,
      land: this.land,
    })
    const edges = this.cover.wet > 0.02 || this.cover.snow > 0.01 || scene.glint > 0.01
    this.renderer.render({ uniforms: this.uniforms, panels: this.panelData, panelCount: count, lut, scene: sceneDue, edges })
  }
}
