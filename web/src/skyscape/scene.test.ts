import { describe, expect, it } from 'vitest'
import { brighten, buildScene, camera, envelope, fallbackArt, flashLevel, horizonAt, keepWithin, linear, nextFlash, project, settledCover, stepCover, transmittance, fov } from './scene'
import { CALM, conditionWeather } from './weather'
import { toVector } from './sky'

const utc = (s: string) => Date.parse(s)
const luminance = (c: number[]) => 0.2126 * c[0]! + 0.7152 * c[1]! + 0.0722 * c[2]!

describe('the view', () => {
  it('faces the equator, the horizon low on the screen', () => {
    expect(camera(45).azimuth).toBe(180)
    expect(camera(-30).azimuth).toBe(0)
    const at = horizonAt(16 / 9)
    expect(at).toBeGreaterThan(0.6)
    expect(at).toBeLessThan(0.8)
  })

  it('projects the point it faces to the middle, and the horizon below it', () => {
    const cam = camera(45)
    const { tanH, tanV } = fov(1.6)
    const mid = project(cam.forward, cam, tanH, tanV)!
    expect(mid[0]).toBeCloseTo(0.5)
    expect(mid[1]).toBeCloseTo(0.5)
    const horizon = project(toVector({ elevation: 0, azimuth: 180 }), cam, tanH, tanV)!
    expect(horizon[1]).toBeCloseTo(horizonAt(1.6), 3)
    // East is to the left when facing south.
    expect(project(toVector({ elevation: 10, azimuth: 150 }), cam, tanH, tanV)![0]).toBeLessThan(0.5)
    expect(project(toVector({ elevation: 0, azimuth: 0 }), cam, tanH, tanV)).toBeNull()
  })
})

describe('the scene', () => {
  const noon = { time: utc('2024-06-20T12:00:00Z'), lat: 45, lon: 0 }
  it('is day at noon and night at midnight', () => {
    expect(buildScene({ ...noon, weather: CALM }).night).toBe(0)
    expect(buildScene({ ...noon, time: utc('2024-12-21T00:00:00Z'), weather: CALM }).night).toBe(1)
  })

  it('casts short, dark shadows under a clear high sun and faint ones under cloud', () => {
    const clear = buildScene({ ...noon, weather: { ...CALM, cloud: 0 } }).shadow
    const grey = buildScene({ ...noon, weather: { ...CALM, cloud: 1 } }).shadow
    expect(clear.strength).toBeGreaterThan(grey.strength * 3)
    expect(grey.blur).toBeGreaterThan(clear.blur)
    // The sun is up and in front: shadows fall down the screen, toward the viewer.
    expect(clear.dy).toBeGreaterThan(0)
    const evening = buildScene({ ...noon, time: utc('2024-06-20T18:30:00Z'), weather: { ...CALM, cloud: 0 } }).shadow
    expect(Math.hypot(evening.dx, evening.dy)).toBeGreaterThan(Math.hypot(clear.dx, clear.dy))
    // The sun is in the west, on the right: shadows fall to the left.
    expect(evening.dx).toBeLessThan(0)
  })

  it('shows a rainbow only with rain, sun low and gaps in the cloud', () => {
    const t = utc('2024-06-20T17:30:00Z')
    expect(buildScene({ ...noon, time: t, weather: { ...CALM, rain: 0.4, cloud: 0.4 } }).rainbow).toBeGreaterThan(0.3)
    expect(buildScene({ ...noon, time: t, weather: { ...CALM, rain: 0.4, cloud: 1 } }).rainbow).toBe(0)
    expect(buildScene({ ...noon, time: t, weather: CALM }).rainbow).toBe(0)
  })

  it('sends the wind across the view', () => {
    // From the west, facing south: blowing to the left.
    expect(buildScene({ ...noon, weather: { ...CALM, wind: 10, windFrom: 270 } }).windAcross).toBeCloseTo(-10)
  })
})

describe('a clear day', () => {
  it('is shown brighter than overcast, twilight or night', () => {
    const clear = brighten(50, conditionWeather('sunny'))
    expect(clear).toBeGreaterThan(2.2)
    expect(clear).toBeLessThanOrEqual(2.5)
    expect(brighten(50, conditionWeather('partlycloudy'))).toBeLessThan(clear)
    expect(brighten(50, conditionWeather('cloudy'))).toBeLessThan(1.1)
    expect(brighten(50, conditionWeather('fog'))).toBeLessThan(1.05)
    expect(brighten(-10, conditionWeather('clear-night'))).toBe(1)
    expect(brighten(2, conditionWeather('sunny'))).toBeLessThan(brighten(10, conditionWeather('sunny')))
  })
})

describe('light through the air', () => {
  it('is white overhead, red low down and gone below the horizon', () => {
    const high = transmittance(80)
    expect(high[2]).toBeGreaterThan(0.6)
    const low = transmittance(2)
    expect(low[0]).toBeGreaterThan(low[2] * 3)
    expect(transmittance(-3)).toEqual([0, 0, 0])
  })
})

describe('wet and snowy panels', () => {
  it('settle with the weather', () => {
    expect(settledCover(CALM)).toEqual({ wet: 0, snow: 0 })
    expect(settledCover(conditionWeather('rainy')).wet).toBeGreaterThan(0.5)
    expect(settledCover(conditionWeather('snowy')).snow).toBeGreaterThan(0.5)
  })

  it('wet quickly, dry slowly, and keep their snow while it freezes', () => {
    const rain = conditionWeather('rainy')
    const wet = stepCover({ wet: 0, snow: 0 }, rain, 10)
    expect(wet.wet).toBeGreaterThan(settledCover(rain).wet * 0.9)
    const drying = stepCover({ wet: 0.8, snow: 0 }, CALM, 60)
    expect(drying.wet).toBeGreaterThan(0.5)
    expect(stepCover({ wet: 0.8, snow: 0 }, CALM, 3600).wet).toBeLessThan(0.01)
    const frozen = stepCover({ wet: 0, snow: 0.8 }, { ...CALM, temperature: -5 }, 300)
    const thaw = stepCover({ wet: 0, snow: 0.8 }, { ...CALM, temperature: 8 }, 300)
    expect(frozen.snow).toBeGreaterThan(thaw.snow)
  })
})

describe('lightning', () => {
  it('flashes only in storms, a few seconds apart', () => {
    let i = 0
    const rand = () => [0.5, 0.2, 0.9][i++ % 3]!
    expect(nextFlash(0, 0, rand)).toBeNull()
    const f = nextFlash(10, 1, rand)!
    expect(f.at).toBeGreaterThan(12)
    expect(f.at).toBeLessThan(31)
    expect(Math.abs(f.x)).toBeLessThanOrEqual(0.8)
  })

  it('flickers bright, then goes dark', () => {
    expect(flashLevel(0, 3)).toBe(1)
    expect(flashLevel(-0.1, 3)).toBe(0)
    expect(flashLevel(0.05, 3)).toBeLessThan(0.6)
    expect(flashLevel(0.12 + (3 % 0.07), 3)).toBeGreaterThan(0.6)
    expect(flashLevel(1, 3)).toBe(0)
  })
})

describe('readability', () => {
  const colors = ['#070C1F', '#3A619A', '#05080A']
  it('keeps to a band inside the theme’s darkest and brightest colors', () => {
    const band = envelope(colors)
    const lums = colors.map((c) => luminance(linear(c)))
    expect(band.min).toBeGreaterThanOrEqual(Math.min(...lums))
    expect(band.max).toBeLessThanOrEqual(Math.max(...lums))
    const bright = keepWithin([1, 1, 1], band)
    expect(luminance(bright)).toBeCloseTo(band.max, 6)
    const dark = keepWithin([0, 0, 0], band)
    expect(luminance(dark)).toBeCloseTo(band.min, 6)
    const mid = [0.02, 0.03, 0.05] as [number, number, number]
    expect(keepWithin(mid, band)).toBe(mid)
  })

  it('draws the gradient without WebGPU inside the band, at noon and at night, in any weather', () => {
    const band = envelope(colors)
    for (const time of [utc('2024-06-20T12:00:00Z'), utc('2024-06-20T19:40:00Z'), utc('2024-12-21T00:00:00Z')]) {
      for (const cond of ['sunny', 'rainy', 'fog', 'snowy']) {
        const css = fallbackArt(buildScene({ time, lat: 45, lon: 0, weather: conditionWeather(cond) }), colors, 1.6)
        expect(css).not.toMatch(/url\(|[{};]/)
        for (const hex of css.match(/#[0-9a-f]{6}/g)!) {
          const y = luminance(linear(hex))
          // Rounding to 8 bits can step a hair past the band, never further.
          expect(y).toBeLessThanOrEqual(band.max * 1.03)
          expect(y).toBeGreaterThanOrEqual(band.min * 0.9)
        }
      }
    }
  })
})
