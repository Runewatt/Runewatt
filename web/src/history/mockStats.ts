// The demo house's long-term statistics for its measuring sensors (temperatures, humidity, power,
// CO₂, batteries): an hourly mean, low and high, made up but steady, shaped like the day of raw
// history the demo seeds (warm afternoons, busy evenings).

export interface DemoSensor {
  entity_id: string
  state: string
  attributes: Record<string, unknown>
}
export interface MeanRow {
  start: number
  end: number
  mean: number
  min: number
  max: number
}

const HOUR = 3_600_000

/** A steady pseudo-random number in [0, 1) for `n`. */
function noise(n: number): number {
  const x = Math.sin(n * 91.345 + 12.11) * 24634.6345
  return x - Math.floor(x)
}

/** A sensor's reading at `t` (ms) around `base`, by kind. */
function at(e: DemoSensor, base: number, t: number): number {
  const d = new Date(t)
  const hour = d.getHours() + d.getMinutes() / 60
  const day = Math.floor(t / 86_400_000)
  const dc = e.attributes.device_class
  const jitter = noise(t / 600_000 + base) - 0.5
  switch (dc) {
    case 'temperature': {
      const amp = e.entity_id.includes('outdoor') ? 4 : 0.9
      // Days differ a little, too.
      return base + amp * Math.sin(((hour - 15) / 24) * Math.PI * 2) * 0.9 - amp * 0.2 + (noise(day) - 0.5) * amp + jitter * 0.25
    }
    case 'humidity':
      return base + 5 * Math.sin((hour / 24) * Math.PI * 2) + (noise(day + 1) - 0.5) * 6 + jitter * 2
    case 'power':
      if (e.entity_id.includes('dishwasher')) return hour > 20 && hour < 22 && noise(day + 3) > 0.35 ? 1800 : 2 + (jitter + 0.5) * 2
      return 280 + (hour > 17 && hour < 23 ? 380 : 0) + (jitter + 0.5) * 90 + (noise(t / 300_000) < 0.06 ? 1300 : 0)
    case 'carbon_dioxide':
      return 480 + (hour > 9 && hour < 18 ? 250 * Math.sin(((hour - 9) / 9) * Math.PI) : 0) + (jitter + 0.5) * 40
    case 'battery':
      // Draining slowly: a little fuller each day further back.
      return Math.min(100, base + ((Date.now() - t) / 86_400_000) * 0.4)
    default:
      return base + jitter * Math.max(1, Math.abs(base) * 0.05)
  }
}

/** Hourly mean, low and high from `start` to `end` (ms), for a sensor with a numeric state and a state class. */
export function demoMeans(e: DemoSensor, start: number, end: number): MeanRow[] {
  const base = Number(e.state)
  if (!Number.isFinite(base) || e.state.trim() === '' || e.attributes.state_class !== 'measurement') return []
  const out: MeanRow[] = []
  const r = (v: number) => Math.round(v * 100) / 100
  for (let t = Math.ceil(start / HOUR) * HOUR; t + HOUR <= end; t += HOUR) {
    let sum = 0
    let lo = Infinity
    let hi = -Infinity
    for (let i = 0; i < 6; i++) {
      const v = at(e, base, t + i * 600_000)
      sum += v
      lo = Math.min(lo, v)
      hi = Math.max(hi, v)
    }
    out.push({ start: t, end: t + HOUR, mean: r(sum / 6), min: r(lo), max: r(hi) })
  }
  return out
}
