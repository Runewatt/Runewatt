// Where the sun, the moon and the stars are, seen from the home, at any moment: the standard
// low-precision formulas (NOAA's solar position, the Astronomical Almanac's moon), good to a
// fraction of a degree, which is plenty for a sky drawn behind the UI and continuous in time.

const RAD = Math.PI / 180
/** Julian days of the Unix epoch. */
const UNIX_JD = 2440587.5
/** J2000.0, as a Julian day. */
const J2000 = 2451545

/** A direction on the sky: `elevation` above the horizon and `azimuth` from north toward east, in degrees. */
export interface Horizontal {
  elevation: number
  azimuth: number
}

/** Right ascension and declination, in radians. */
interface Equatorial {
  ra: number
  dec: number
}

export const julianDay = (ms: number) => ms / 86_400_000 + UNIX_JD

const wrap360 = (deg: number) => ((deg % 360) + 360) % 360

/** Greenwich mean sidereal time, in degrees. */
export function siderealDegrees(jd: number): number {
  const d = jd - J2000
  const t = d / 36525
  return wrap360(280.46061837 + 360.98564736629 * d + 0.000387933 * t * t - (t * t * t) / 38_710_000)
}

/** The obliquity of the ecliptic, in radians. */
function obliquity(t: number): number {
  const omega = (125.04 - 1934.136 * t) * RAD
  const eps0 = 23 + (26 + (21.448 - t * (46.815 + t * (0.00059 - t * 0.001813))) / 60) / 60
  return (eps0 + 0.00256 * Math.cos(omega)) * RAD
}

function sunEquatorial(jd: number): Equatorial {
  const t = (jd - J2000) / 36525
  const l0 = wrap360(280.46646 + t * (36000.76983 + t * 0.0003032))
  const m = (357.52911 + t * (35999.05029 - 0.0001537 * t)) * RAD
  const c = Math.sin(m) * (1.914602 - t * (0.004817 + 0.000014 * t)) + Math.sin(2 * m) * (0.019993 - 0.000101 * t) + Math.sin(3 * m) * 0.000289
  const omega = (125.04 - 1934.136 * t) * RAD
  const lambda = (l0 + c - 0.00569 - 0.00478 * Math.sin(omega)) * RAD
  const eps = obliquity(t)
  return { ra: Math.atan2(Math.cos(eps) * Math.sin(lambda), Math.cos(lambda)), dec: Math.asin(Math.sin(eps) * Math.sin(lambda)) }
}

function moonEquatorial(jd: number): Equatorial {
  const d = jd - J2000
  const l = (218.316 + 13.176396 * d) * RAD
  const m = (134.963 + 13.064993 * d) * RAD
  const f = (93.272 + 13.22935 * d) * RAD
  const lon = l + 6.289 * RAD * Math.sin(m)
  const lat = 5.128 * RAD * Math.sin(f)
  const eps = obliquity(d / 36525)
  return {
    ra: Math.atan2(Math.sin(lon) * Math.cos(eps) - Math.tan(lat) * Math.sin(eps), Math.cos(lon)),
    dec: Math.asin(Math.sin(lat) * Math.cos(eps) + Math.cos(lat) * Math.sin(eps) * Math.sin(lon)),
  }
}

/** Where a body at `eq` stands over the horizon at latitude `lat` and longitude `lon` (degrees). */
function horizontal(eq: Equatorial, jd: number, lat: number, lon: number): Horizontal {
  const h = (siderealDegrees(jd) + lon) * RAD - eq.ra
  const phi = lat * RAD
  const sinEl = Math.sin(phi) * Math.sin(eq.dec) + Math.cos(phi) * Math.cos(eq.dec) * Math.cos(h)
  const el = Math.asin(Math.max(-1, Math.min(1, sinEl)))
  const az = Math.atan2(-Math.cos(eq.dec) * Math.sin(h), Math.sin(eq.dec) * Math.cos(phi) - Math.cos(eq.dec) * Math.sin(phi) * Math.cos(h))
  return { elevation: el / RAD, azimuth: wrap360(az / RAD) }
}

/** The sun's place in the sky at `ms` (Unix milliseconds), without refraction. */
export const sunPosition = (ms: number, lat: number, lon: number): Horizontal => {
  const jd = julianDay(ms)
  return horizontal(sunEquatorial(jd), jd, lat, lon)
}

/** The moon's place in the sky at `ms`, without parallax or refraction. */
export const moonPosition = (ms: number, lat: number, lon: number): Horizontal => {
  const jd = julianDay(ms)
  return horizontal(moonEquatorial(jd), jd, lat, lon)
}

/** How much of the moon's face is lit, 0 (new) to 1 (full), from its angle to the sun. */
export function moonIllumination(ms: number): number {
  const jd = julianDay(ms)
  const s = sunEquatorial(jd)
  const m = moonEquatorial(jd)
  const cosElong = Math.sin(s.dec) * Math.sin(m.dec) + Math.cos(s.dec) * Math.cos(m.dec) * Math.cos(s.ra - m.ra)
  return (1 - cosElong) / 2
}

/** A unit vector in the scene's frame: x east, y up, z south (so -z faces north). */
export type Vec3 = [number, number, number]

/** `h` as a unit vector in the scene's frame (x east, y up, z south). */
export function toVector(h: Horizontal): Vec3 {
  const el = h.elevation * RAD
  const az = h.azimuth * RAD
  return [Math.cos(el) * Math.sin(az), Math.sin(el), -Math.cos(el) * Math.cos(az)]
}

/**
 * The rotation that takes a direction fixed among the stars (x toward the March equinox, z toward
 * the celestial north pole) into the scene's frame (x east, y up, z south), as a column-major 3x3:
 * the stars turn with the hours and stand as they do over the home.
 */
export function starRotation(ms: number, lat: number, lon: number): number[] {
  const lst = (siderealDegrees(julianDay(ms)) + lon) * RAD
  const phi = lat * RAD
  // Each equatorial basis vector, through hour angle, to horizontal (east, up, south).
  const col = (ra: number, dec: number): Vec3 => {
    const h = lst - ra
    const sinEl = Math.sin(phi) * Math.sin(dec) + Math.cos(phi) * Math.cos(dec) * Math.cos(h)
    const east = -Math.cos(dec) * Math.sin(h)
    const north = Math.sin(dec) * Math.cos(phi) - Math.cos(dec) * Math.sin(phi) * Math.cos(h)
    return [east, sinEl, -north]
  }
  return [...col(0, 0), ...col(Math.PI / 2, 0), ...col(0, Math.PI / 2)]
}
