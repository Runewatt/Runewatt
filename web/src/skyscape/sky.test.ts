import { describe, expect, it } from 'vitest'
import { moonIllumination, moonPosition, starRotation, sunPosition, toVector } from './sky'

const utc = (s: string) => Date.parse(s)

describe('sun position', () => {
  it('stands high at noon on the June solstice and low in December', () => {
    // 40° N on the prime meridian: the noon sun is 90 - 40 + 23.44 high in June, 90 - 40 - 23.44 in December.
    expect(sunPosition(utc('2024-06-20T12:02:00Z'), 40, 0).elevation).toBeCloseTo(73.4, 0)
    expect(sunPosition(utc('2024-12-21T11:58:00Z'), 40, 0).elevation).toBeCloseTo(26.6, 0)
  })

  it('stands due south at local noon in the north, and north in the south', () => {
    expect(sunPosition(utc('2024-06-20T12:02:00Z'), 40, 0).azimuth).toBeCloseTo(180, -1)
    const az = sunPosition(utc('2024-06-20T12:02:00Z'), -33, 0).azimuth
    expect(Math.min(az, 360 - az)).toBeLessThan(10)
  })

  it('rises in the east and sets in the west', () => {
    // New York, March equinox: up about 10:55 UTC, down about 23:10 UTC.
    const rise = sunPosition(utc('2024-03-20T10:57:00Z'), 40.71, -74.0)
    expect(Math.abs(rise.elevation)).toBeLessThan(1.5)
    expect(rise.azimuth).toBeGreaterThan(80)
    expect(rise.azimuth).toBeLessThan(100)
    const set = sunPosition(utc('2024-03-20T23:10:00Z'), 40.71, -74.0)
    expect(Math.abs(set.elevation)).toBeLessThan(1.5)
    expect(set.azimuth).toBeGreaterThan(260)
    expect(set.azimuth).toBeLessThan(280)
  })

  it('is below the horizon at midnight', () => {
    expect(sunPosition(utc('2024-06-21T00:00:00Z'), 51.5, 0).elevation).toBeLessThan(-10)
  })
})

describe('moon', () => {
  it('is full and new on the right days', () => {
    expect(moonIllumination(utc('2024-01-25T17:54:00Z'))).toBeGreaterThan(0.99)
    expect(moonIllumination(utc('2024-01-11T11:57:00Z'))).toBeLessThan(0.01)
    // First quarter: about half lit.
    expect(moonIllumination(utc('2024-01-18T03:53:00Z'))).toBeCloseTo(0.5, 1)
  })

  it('stands roughly opposite the sun when full', () => {
    const t = utc('2024-01-25T17:54:00Z')
    const sun = toVector(sunPosition(t, 40, 0))
    const moon = toVector(moonPosition(t, 40, 0))
    const dot = sun[0] * moon[0] + sun[1] * moon[1] + sun[2] * moon[2]
    expect(dot).toBeLessThan(-0.95)
  })
})

describe('stars', () => {
  it('turns the sky with an orthonormal rotation', () => {
    const m = starRotation(utc('2024-09-01T03:00:00Z'), 47.6, -122.3)
    const col = (i: number) => [m[i * 3]!, m[i * 3 + 1]!, m[i * 3 + 2]!]
    const dot = (a: number[], b: number[]) => a[0]! * b[0]! + a[1]! * b[1]! + a[2]! * b[2]!
    for (let i = 0; i < 3; i++) {
      expect(dot(col(i), col(i))).toBeCloseTo(1, 6)
      for (let j = i + 1; j < 3; j++) expect(dot(col(i), col(j))).toBeCloseTo(0, 6)
    }
  })

  it('puts the celestial pole due north at the latitude’s height', () => {
    const lat = 47.6
    const m = starRotation(utc('2024-09-01T03:00:00Z'), lat, -122.3)
    const pole = [m[6]!, m[7]!, m[8]!]
    expect((Math.asin(pole[1]!) * 180) / Math.PI).toBeCloseTo(lat, 4)
    expect(pole[0]).toBeCloseTo(0, 6)
    expect(pole[2]).toBeLessThan(0) // -z is north
  })
})

describe('directions', () => {
  it('maps the compass onto x east, y up, z south', () => {
    const near = (a: number[], b: number[]) => a.forEach((v, i) => expect(v).toBeCloseTo(b[i]!, 6))
    near(toVector({ elevation: 0, azimuth: 90 }), [1, 0, 0])
    near(toVector({ elevation: 0, azimuth: 180 }), [0, 0, 1])
    near(toVector({ elevation: 90, azimuth: 0 }), [0, 1, 0])
  })
})
