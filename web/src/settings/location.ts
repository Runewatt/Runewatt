// Where the home is: sunrise and sunset, `sun` triggers, the home zone and the clock all use it.
// A new Runewatt starts where Home Assistant does, in Amsterdam on UTC, until someone sets it.

/** The default home, as a new server has it. */
export const DEFAULT_HOME = { latitude: 52.3731339, longitude: 4.8903147 } as const

/** True while the home is still at the default location. */
export function isDefaultHome(c: { latitude?: number; longitude?: number } | null | undefined): boolean {
  return !!c && c.latitude === DEFAULT_HOME.latitude && c.longitude === DEFAULT_HOME.longitude
}

/** This browser's IANA time zone, such as America/Chicago. */
export function browserTimeZone(): string | null {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || null
  } catch {
    return null
  }
}

export interface Position {
  latitude: number
  longitude: number
  /** Meters above sea level, when the device knows. */
  elevation: number | null
}

/** Four decimals: about 11 meters, plenty for the sun and the home zone. */
const round = (x: number) => Math.round(x * 1e4) / 1e4

/** Ask the browser where this device is. The browser asks the person first. */
export function currentPosition(geo: Geolocation | undefined = globalThis.navigator?.geolocation): Promise<Position> {
  return new Promise((resolve, reject) => {
    if (!geo) return reject(new Error("This browser can't tell where it is. Enter the latitude and longitude below."))
    geo.getCurrentPosition(
      (p) =>
        resolve({
          latitude: round(p.coords.latitude),
          longitude: round(p.coords.longitude),
          elevation: p.coords.altitude == null ? null : Math.round(p.coords.altitude),
        }),
      (e) =>
        reject(
          new Error(
            e.code === 1
              ? 'The browser was not allowed to share where it is. Allow it, or enter the latitude and longitude below.'
              : "The browser couldn't find where it is. Try again, or enter the latitude and longitude below.",
          ),
        ),
      { enableHighAccuracy: false, timeout: 20_000, maximumAge: 600_000 },
    )
  })
}

/** A time from `sun.sun` (UTC, ISO 8601) as a clock time in the home's time zone. */
export function homeTime(iso: unknown, timeZone: string | undefined, locale?: string): string | null {
  if (typeof iso !== 'string') return null
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return null
  try {
    return d.toLocaleTimeString(locale, { hour: 'numeric', minute: '2-digit', timeZone })
  } catch {
    return d.toLocaleTimeString(locale, { hour: 'numeric', minute: '2-digit' })
  }
}
