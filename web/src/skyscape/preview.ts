// Trying the sky in other weather and at other hours (Settings › Appearance), and what the
// running sky reports back. Kept in memory only: a reload shows the real sky again.
import { reactive } from 'vue'
import type { LandSource } from './skyline'
import type { PreviewWeather, SkyWeather } from './weather'

export const skyPreview = reactive({
  /** Weather to show instead of the real one; null for the real weather. */
  weather: null as PreviewWeather | null,
  /** Weather set by hand (Fine-tune), every number of it; over `weather` when set. */
  custom: null as SkyWeather | null,
  /** The hour of day (0–24, home time) to show; null for now. */
  hour: null as number | null,
  /** Running through a whole day, a minute at a time. */
  playing: false,
})

export const skyStatus = reactive({
  /** How the sky is drawn: with WebGPU, as a gradient without it, or not at all (another backdrop). */
  mode: 'off' as 'webgpu' | 'gradient' | 'off',
  /** Whether it reaches past white on this display. */
  hdr: false,
  /** Still: the device asks for reduced motion. */
  still: false,
  /** Where the hills come from. */
  land: 'made' as LandSource,
})

/** The hour of day (fractional) at `ms` in time zone `tz` (the browser's when unknown). */
export function hourIn(ms: number, tz: string | undefined): number {
  try {
    const parts = new Intl.DateTimeFormat('en-US', { timeZone: tz || undefined, hour: 'numeric', minute: 'numeric', second: 'numeric', hourCycle: 'h23' }).formatToParts(new Date(ms))
    const get = (t: string) => Number(parts.find((p) => p.type === t)?.value ?? 0)
    return get('hour') + get('minute') / 60 + get('second') / 3600
  } catch {
    const d = new Date(ms)
    return d.getHours() + d.getMinutes() / 60 + d.getSeconds() / 3600
  }
}

/** The moment to draw: now, or today at `hour` home time (the nearest such moment). */
export function previewTime(now: number, hour: number | null, tz: string | undefined): number {
  if (hour === null) return now
  let diff = hour - hourIn(now, tz)
  if (diff > 12) diff -= 24
  if (diff < -12) diff += 24
  return now + diff * 3_600_000
}

/** How fast "Play a day" runs: home hours per real second. */
export const DAY_SPEED = 24 / 48
