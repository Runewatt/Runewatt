// What the sky behind the UI shows at a moment: the sun, moon and stars over the home, the
// weather, the light, where panels' shadows fall, and how wet or snowy their tops are. Pure
// numbers, shared by the WebGPU renderer and the gradient drawn where there's no WebGPU.
import { moonIllumination, moonPosition, starRotation, sunPosition, toVector, type Horizontal, type Vec3 } from './sky'
import type { SkyWeather } from './weather'

const RAD = Math.PI / 180

export interface Camera {
  /** The way the view faces, with right and up across it, in the sky's frame (x east, y up, z south). */
  forward: Vec3
  right: Vec3
  up: Vec3
  /** The compass bearing the view faces, in degrees. */
  azimuth: number
}

export interface Scene {
  sun: Horizontal
  moon: Horizontal
  /** How much of the moon's face is lit, 0 to 1. */
  moonLit: number
  sunDir: Vec3
  moonDir: Vec3
  /** Column-major rotation from the stars' frame to the sky's. */
  stars: number[]
  camera: Camera
  weather: SkyWeather
  /** 0 by day to 1 in full night (the sun 12° or more below the horizon). */
  night: number
  /** The wind across the view: positive blows to the right, in m/s. */
  windAcross: number
  /** The light that casts panel shadows: offset in CSS px (x right, y down), and how dark they are. */
  shadow: { dx: number; dy: number; strength: number; blur: number }
  /** How strongly a rainbow shows, 0 to 1. */
  rainbow: number
  /** How bright the sun's own glints are, 0 to 1 (its disk is up and the sky clear enough). */
  glint: number
  /** How much brighter than usual to show the sky: a clear day fills the theme's band, overcast and night don't. */
  brighten: number
}

const dot = (a: Vec3, b: Vec3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
const cross = (a: Vec3, b: Vec3): Vec3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
const norm = (a: Vec3): Vec3 => {
  const l = Math.hypot(a[0], a[1], a[2]) || 1
  return [a[0] / l, a[1] / l, a[2] / l]
}
export const clamp = (x: number, lo = 0, hi = 1) => Math.max(lo, Math.min(hi, x))
export const smoothstep = (a: number, b: number, x: number) => {
  const t = clamp((x - a) / (b - a))
  return t * t * (3 - 2 * t)
}

/** How far the view looks up from the horizon, in degrees: the horizon sits low on the screen. */
export const VIEW_PITCH = 16

/** The view faces the equator, where the sun and moon cross the sky. */
export function camera(lat: number): Camera {
  const azimuth = lat >= 0 ? 180 : 0
  const forward = toVector({ elevation: VIEW_PITCH, azimuth })
  const right = norm(cross(forward, [0, 1, 0]))
  const up = cross(right, forward)
  return { forward, right, up, azimuth }
}

/** Where a direction lands on screen, as fractions of the width and height (0 to 1 across the
 *  screen; outside it when off-screen), for a view `tanH` and `tanV` wide; null behind the view. */
export function project(dir: Vec3, cam: Camera, tanH: number, tanV: number): [number, number] | null {
  const z = dot(dir, cam.forward)
  if (z <= 1e-3) return null
  return [0.5 + (dot(dir, cam.right) / z / tanH) * 0.5, 0.5 - (dot(dir, cam.up) / z / tanV) * 0.5]
}

/** The view's half-widths (as tangents) for a screen `aspect` (width / height) wide. */
export function fov(aspect: number): { tanH: number; tanV: number } {
  // About 70° tall on a wide screen; a tall one keeps a 64° wide view and sees more sky.
  const tanV = Math.max(0.7, 0.62 / Math.max(aspect, 0.1))
  return { tanH: tanV * aspect, tanV }
}

export interface SceneInput {
  /** Unix milliseconds. */
  time: number
  lat: number
  lon: number
  weather: SkyWeather
}

export function buildScene({ time, lat, lon, weather }: SceneInput): Scene {
  const sun = sunPosition(time, lat, lon)
  const moon = moonPosition(time, lat, lon)
  const moonLit = moonIllumination(time)
  const sunDir = toVector(sun)
  const moonDir = toVector(moon)
  const cam = camera(lat)
  const night = smoothstep(-2, -12, sun.elevation)
  // The wind blows toward the opposite of where it comes from.
  const toward = toVector({ elevation: 0, azimuth: weather.windFrom + 180 })
  const windAcross = dot(toward, cam.right) * weather.wind

  // Shadows: from the sun by day, the moon on a bright night; long when the light is low, soft and
  // faint under cloud. A panel stands about 7 px off the scene.
  const moonUp = moon.elevation > 2 && night > 0.5
  const light = sun.elevation > -1 || !moonUp ? sunDir : moonDir
  const lightEl = Math.max(light === sunDir ? sun.elevation : moon.elevation, 4)
  const strengthBase = light === sunDir ? smoothstep(-1, 6, sun.elevation) : moonLit * 0.5 * smoothstep(2, 10, moon.elevation)
  const clear = 1 - weather.cloud * 0.85
  const len = clamp(7 / Math.tan(lightEl * RAD), 3, 38)
  const across = dot(light, cam.right)
  const upward = dot(light, cam.up)
  const l2 = Math.hypot(across, upward) || 1
  const shadow = {
    dx: (-across / l2) * len,
    dy: (upward / l2) * len,
    strength: 0.55 * strengthBase * clear,
    blur: 6 + 22 * weather.cloud + len * 0.25,
  }

  // A rainbow needs the sun low behind you and rain falling in front, with gaps in the cloud.
  const rainbow = clamp(weather.rain * 3) * smoothstep(0.85, 0.45, weather.cloud) * smoothstep(0, 4, sun.elevation) * smoothstep(42, 30, sun.elevation)
  const glint = smoothstep(-1, 3, sun.elevation) * smoothstep(0.8, 0.2, weather.cloud) * (1 - weather.fog)
  return { sun, moon, moonLit, sunDir, moonDir, stars: starRotation(time, lat, lon), camera: cam, weather, night, windAcross, shadow, rainbow, glint, brighten: brighten(sun.elevation, weather) }
}

/**
 * How much brighter to show the sky for clear daylight. The exposure follows the zenith, which
 * keeps a clear noon sky in the lower half of the theme's band, darker than it looks outside; a
 * clear day is shown up to 2.5 times brighter, so it fills the band, while cloud, fog and
 * twilight bring it back down to the darker, flatter look of overcast and night.
 */
export function brighten(sunElevation: number, w: Pick<SkyWeather, 'cloud' | 'fog'>): number {
  const clear = clamp(1 - w.cloud) ** 1.5 * (1 - clamp(w.fog))
  return 1 + 1.5 * smoothstep(-2, 12, sunElevation) * clear
}

// ---- Accumulation: water beading on panel tops, snow piling on them ----

export interface Cover {
  /** How wet panel tops are, 0 to 1. */
  wet: number
  /** How deep the snow on them is, 0 to 1. */
  snow: number
}

/** Where wetness and snow settle under steady weather. */
export function settledCover(w: SkyWeather): Cover {
  return { wet: w.rain > 0.02 ? clamp(0.35 + w.rain) : 0, snow: w.snow > 0.02 ? clamp(0.3 + w.snow) : 0 }
}

/**
 * Cover after `dt` seconds of `w`: tops wet within seconds of rain and dry over a few minutes;
 * snow builds up over a minute or two, and melts slowly above freezing (rain melts it faster).
 */
export function stepCover(c: Cover, w: SkyWeather, dt: number): Cover {
  const goal = settledCover(w)
  const wetRate = goal.wet > c.wet ? 0.25 : 1 / 240
  const freezing = w.temperature !== null && w.temperature <= 0
  const snowRate = goal.snow > c.snow ? 1 / 45 : freezing ? 1 / 1800 : w.rain > 0.02 ? 1 / 60 : 1 / 300
  const ease = (from: number, to: number, rate: number) => to + (from - to) * Math.exp(-rate * dt)
  return { wet: ease(c.wet, goal.wet, wetRate), snow: ease(c.snow, goal.snow, snowRate) }
}

// ---- Lightning ----

export interface Flash {
  /** When it strikes, in seconds on the renderer's clock. */
  at: number
  /** Across the screen, -1 (left) to 1 (right). */
  x: number
  seed: number
}

/** The next strike after `now` for a storm of `thunder` (0 to 1): every 3 to 20 seconds. */
export function nextFlash(now: number, thunder: number, rand: () => number): Flash | null {
  if (thunder <= 0.02) return null
  const gap = (3 + rand() * 9) / clamp(thunder, 0.3, 1)
  return { at: now + gap, x: rand() * 1.6 - 0.8, seed: rand() * 100 }
}

/** A strike's brightness `t` seconds after it starts: a few quick flickers, then dark. */
export function flashLevel(t: number, seed: number): number {
  if (t < 0 || t > 0.9) return 0
  const pulses = [0, 0.11 + (seed % 0.07), 0.27 + (seed % 0.13)]
  let level = 0
  for (const [i, p] of pulses.entries()) {
    const dt = t - p
    if (dt >= 0) level = Math.max(level, (i === 0 ? 1 : 0.75) * Math.exp(-dt * 16))
  }
  return level
}

// ---- Light in the air ----

/** Air at the home's altitude: Rayleigh, Mie and ozone, per km (the renderer uses the same). */
const BETA_R: Vec3 = [5.802e-3, 13.558e-3, 33.1e-3]
const BETA_M = 4.4e-3
const BETA_O: Vec3 = [0.65e-3, 1.881e-3, 0.085e-3]
const R_GROUND = 6360
const R_TOP = 6440

/** How much sunlight of each color reaches the ground through the air from `elevation` degrees: white at noon, red at sunset, none below. */
export function transmittance(elevation: number): Vec3 {
  const el = elevation * RAD
  const d: Vec3 = [Math.cos(el), Math.sin(el), 0]
  const o: Vec3 = [0, R_GROUND + 0.2, 0]
  // Hidden behind the earth.
  const b = dot(o, d)
  const cg = dot(o, o) - R_GROUND * R_GROUND
  if (b < 0 && b * b - cg > 0) return [0, 0, 0]
  const tTop = -b + Math.sqrt(b * b - (dot(o, o) - R_TOP * R_TOP))
  const steps = 32
  const ds = tTop / steps
  const od: Vec3 = [0, 0, 0]
  for (let i = 0; i < steps; i++) {
    const t = (i + 0.5) * ds
    const p: Vec3 = [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t]
    const h = Math.hypot(p[0], p[1], p[2]) - R_GROUND
    const r = Math.exp(-h / 8)
    const m = Math.exp(-h / 1.2)
    const oz = Math.max(0, 1 - Math.abs(h - 25) / 15)
    for (let c = 0; c < 3; c++) od[c] = od[c]! + (BETA_R[c]! * r + BETA_M * m + BETA_O[c]! * oz) * ds
  }
  return [Math.exp(-od[0]), Math.exp(-od[1]), Math.exp(-od[2])]
}

// ---- Readability ----

/** sRGB hex to linear RGB. */
export function linear(hex: string): Vec3 {
  const n = parseInt(hex.replace('#', '').replace(/^(.)(.)(.)$/, '$1$1$2$2$3$3'), 16) || 0
  const ch = (v: number) => {
    const s = v / 255
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
  }
  return [ch((n >> 16) & 255), ch((n >> 8) & 255), ch(n & 255)]
}
const luminance = (c: Vec3) => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]

/**
 * The brightness band the sky keeps to, as relative luminance: between the darkest and the
 * brightest of the theme's backdrop colors, which the theme's checks found text reads on. Small
 * bright marks (the sun, moon, stars, lightning, glints on water and snow) may go past it.
 */
export function envelope(colors: string[]): { min: number; max: number } {
  const ls = colors.map((c) => luminance(linear(c)))
  if (!ls.length) return { min: 0, max: 1 }
  // A little inside the band, for rounding to 8 bits and dithering.
  return { min: Math.min(...ls) * 1.03, max: Math.max(...ls) * 0.96 }
}

/** `c` (linear) kept within the band, its hue held. */
export function keepWithin(c: Vec3, band: { min: number; max: number }): Vec3 {
  const y = luminance(c)
  if (y > band.max && y > 0) return c.map((v) => (v * band.max) / y) as Vec3
  if (y < band.min) return c.map((v) => v + (band.min - y)) as Vec3
  return c
}

const toHex = (c: Vec3) =>
  '#' + c.map((v) => {
    const s = v <= 0.0031308 ? v * 12.92 : 1.055 * Math.max(v, 0) ** (1 / 2.4) - 0.055
    return Math.round(clamp(s) * 255).toString(16).padStart(2, '0')
  }).join('')

const mix3 = (a: Vec3, b: Vec3, t: number): Vec3 => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]

/** Sky colors (zenith, horizon) by the sun's elevation, for the drawing without WebGPU. */
const SKY_STOPS: [number, string, string][] = [
  [-18, '#03060e', '#070c18'],
  [-10, '#060c1e', '#141a33'],
  [-5, '#0f1a3a', '#4a3a5a'],
  [-1, '#1d2f5c', '#c0704a'],
  [3, '#2c4c86', '#e39a62'],
  [10, '#3566a8', '#d9b48e'],
  [25, '#3a72bb', '#a9c6e2'],
  [60, '#2f68b4', '#9ec2e8'],
]
function skyStop(el: number): [Vec3, Vec3] {
  const i = SKY_STOPS.findIndex((s) => s[0] > el)
  if (i === 0) return [linear(SKY_STOPS[0]![1]), linear(SKY_STOPS[0]![2])]
  if (i < 0) return [linear(SKY_STOPS.at(-1)![1]), linear(SKY_STOPS.at(-1)![2])]
  const [e0, z0, h0] = SKY_STOPS[i - 1]!
  const [e1, z1, h1] = SKY_STOPS[i]!
  const t = (el - e0) / (e1 - e0)
  return [mix3(linear(z0), linear(z1), t), mix3(linear(h0), linear(h1), t)]
}

/**
 * The sky as CSS gradients, for browsers without WebGPU (and while it starts): the right colors for
 * the hour and the weather, a glow where the sun or moon is, and the land along the bottom, all
 * within the theme's brightness band. `colors` are the backdrop's: night tint, brightest, land.
 */
export function fallbackArt(s: Scene, colors: string[], aspect: number): string {
  const band = envelope(colors)
  let [zen, hor] = skyStop(s.sun.elevation)
  const grey = (c: Vec3, k: number): Vec3 => {
    const y = luminance(c) * k
    return [y, y * 1.02, y * 1.06]
  }
  const w = s.weather
  const overcast = clamp(w.cloud * 0.9 + w.fog * 0.5)
  const dim = 1 - 0.45 * clamp(w.rain + w.snow * 0.5 + w.thunder * 0.5)
  zen = mix3(zen, grey(zen, 0.9), overcast).map((v) => v * dim) as Vec3
  hor = mix3(hor, grey(hor, 0.9), overcast).map((v) => v * dim) as Vec3
  const night = colors[0] ? linear(colors[0]) : ([0.003, 0.004, 0.009] as Vec3)
  zen = mix3(zen, night, s.night * 0.6)
  const land = colors[2] ? linear(colors[2]) : mix3(hor, [0, 0, 0], 0.8)
  const keep = (c: Vec3) => toHex(keepWithin(c, band))
  const layers: string[] = []
  const { tanH, tanV } = fov(aspect)
  const light = s.sun.elevation > -4 ? s.sunDir : s.moon.elevation > 0 ? s.moonDir : null
  const at = light ? project(light, s.camera, tanH, tanV) : null
  if (at && light) {
    const glow = light === s.sunDir ? mix3(hor, [1, 0.8, 0.55], 0.5) : ([0.06, 0.07, 0.09] as Vec3)
    const x = Math.round(clamp(at[0], -0.2, 1.2) * 100)
    const y = Math.round(clamp(at[1], -0.2, 1.2) * 100)
    layers.push(`radial-gradient(ellipse 38% 30% at ${x}% ${y}%, ${keep(glow)}, transparent 70%)`)
  }
  const horizon = Math.round(horizonAt(aspect) * 100)
  layers.push(`linear-gradient(to bottom, transparent ${horizon}%, ${keep(mix3(land, hor, 0.25))} ${horizon}%, ${keep(land)} 100%)`)
  layers.push(`linear-gradient(to bottom, ${keep(zen)} 0%, ${keep(mix3(zen, hor, 0.5))} ${Math.round(horizon * 0.65)}%, ${keep(hor)} ${horizon}%)`)
  return layers.join(', ')
}

/** Where the horizon crosses the screen, as a fraction of its height from the top. */
export function horizonAt(aspect: number): number {
  const { tanV } = fov(aspect)
  return 0.5 + (Math.tan(VIEW_PITCH * RAD) / tanV) * 0.5
}
