// The demo house's sun.sun, worked out as the server does (the NOAA sunrise equation), so the demo's sunrise and
// sunset are when they really are where it is. The real server computes its own; this is only for the demo.
const RAD = Math.PI / 180
const J2000 = 2451545
const TILT = 23.4397 * RAD

const julian = (t: number) => t / 86_400_000 + 2440587.5
const fromJulian = (j: number) => (j - 2440587.5) * 86_400_000

/** Where the sun is along its path on day `d` (days since J2000): its ecliptic longitude, and its anomaly. */
function path(d: number) {
  const m = ((357.5291 + 0.98560028 * d) % 360) * RAD
  const c = (1.9148 * Math.sin(m) + 0.02 * Math.sin(2 * m) + 0.0003 * Math.sin(3 * m)) * RAD
  return { m, lambda: m + c + Math.PI + 102.9372 * RAD }
}

/** Solar noon on day `n` at `lon`, and the hour angle (in days) at which the sun is at `altitude`, or null if it isn't. */
function day(n: number, lat: number, lon: number, altitude: number): { transit: number; half: number | null } {
  const mean = n - lon / 360
  const { m, lambda } = path(mean)
  const transit = J2000 + mean + 0.0053 * Math.sin(m) - 0.0069 * Math.sin(2 * lambda)
  const dec = Math.asin(Math.sin(lambda) * Math.sin(TILT))
  const cos = (Math.sin(altitude * RAD) - Math.sin(lat * RAD) * Math.sin(dec)) / (Math.cos(lat * RAD) * Math.cos(dec))
  return { transit, half: Math.abs(cos) > 1 ? null : Math.acos(cos) / (2 * Math.PI) }
}

/** The sun's elevation and azimuth (degrees, azimuth from north) at time `t`. */
export function sunPosition(t: number, lat: number, lon: number): { elevation: number; azimuth: number } {
  const d = julian(t) - J2000
  const { lambda } = path(d)
  const ra = Math.atan2(Math.cos(TILT) * Math.sin(lambda), Math.cos(lambda))
  const dec = Math.asin(Math.sin(TILT) * Math.sin(lambda))
  const gmst = ((280.46061837 + 360.98564736629 * d) % 360) * RAD
  const h = gmst + lon * RAD - ra
  const phi = lat * RAD
  const elevation = Math.asin(Math.sin(phi) * Math.sin(dec) + Math.cos(phi) * Math.cos(dec) * Math.cos(h)) / RAD
  const azimuth = (Math.atan2(-Math.sin(h), Math.tan(dec) * Math.cos(phi) - Math.sin(phi) * Math.cos(h)) / RAD + 360) % 360
  return { elevation, azimuth }
}

/** The first time after `t` that `at(dayNumber)` gives, looking a few days around. */
function next(t: number, at: (n: number) => number | null): string | null {
  const today = Math.round(julian(t) - J2000)
  for (let n = today - 1; n <= today + 3; n++) {
    const j = at(n)
    if (j !== null && fromJulian(j) > t) return new Date(Math.round(fromJulian(j) / 1000) * 1000).toISOString()
  }
  return null
}

/** sun.sun's state and attributes at time `t` for a home at `lat`, `lon`, as the server gives them. */
export function sunState(t: number, lat: number, lon: number): { state: string; attributes: Record<string, unknown> } {
  const cross = (altitude: number, sign: 1 | -1) => (n: number) => {
    const { transit, half } = day(n, lat, lon, altitude)
    return half === null ? null : transit + sign * half
  }
  const { elevation, azimuth } = sunPosition(t, lat, lon)
  const noon = next(t, (n) => day(n, lat, lon, -0.833).transit)
  const midnight = next(t, (n) => day(n, lat, lon, -0.833).transit + 0.5)
  return {
    state: elevation > -0.833 ? 'above_horizon' : 'below_horizon',
    attributes: {
      next_dawn: next(t, cross(-6, -1)),
      next_dusk: next(t, cross(-6, 1)),
      next_midnight: midnight,
      next_noon: noon,
      next_rising: next(t, cross(-0.833, -1)),
      next_setting: next(t, cross(-0.833, 1)),
      elevation: Math.round(elevation * 100) / 100,
      azimuth: Math.round(azimuth * 100) / 100,
      // Rising until solar noon, which comes before the next midnight.
      rising: !!noon && !!midnight && noon < midnight,
      friendly_name: 'Sun',
    },
  }
}
