// Where the home is: sunrise and sunset, `sun` triggers, the home zone and the clock all use it.
// A new Runewatt starts where Home Assistant does, in Amsterdam on UTC, until someone sets it.

import { t } from '@/i18n'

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
    if (!geo) return reject(new Error(t('lp.no_geo')))
    geo.getCurrentPosition(
      (p) =>
        resolve({
          latitude: round(p.coords.latitude),
          longitude: round(p.coords.longitude),
          elevation: p.coords.altitude == null ? null : Math.round(p.coords.altitude),
        }),
      (e) => reject(Object.assign(new Error(t(e.code === 1 ? 'lp.denied' : 'lp.not_found')), { code: e.code })),
      { enableHighAccuracy: false, timeout: 20_000, maximumAge: 600_000 },
    )
  })
}

/** What [`locate`] needs from the browser (a test's stand-ins). */
export interface LocateEnv {
  /** `isSecureContext`: browsers share where they are only with HTTPS pages and localhost. */
  secure?: boolean
  geo?: Geolocation
  permissions?: Pick<Permissions, 'query'>
}

function browserEnv(): LocateEnv {
  const nav = globalThis.navigator as Navigator | undefined
  return { secure: globalThis.isSecureContext, geo: nav?.geolocation, permissions: nav?.permissions }
}

/**
 * Where this device is, for "Use where this device is": call it only from the button, so the
 * browser asks when the person means it to. Explains what's in the way before asking: a plain
 * http:// page (no browser shares a location with one), or a site permission set to never.
 */
export async function locate(env: LocateEnv = browserEnv()): Promise<Position> {
  if (env.secure === false) throw new Error(t('lp.insecure'))
  if (!env.geo) throw new Error(t('lp.no_geo'))
  let state: PermissionState | undefined
  try {
    state = (await env.permissions?.query({ name: 'geolocation' }))?.state
  } catch {
    // Not every browser can say; asking still works.
  }
  try {
    return await currentPosition(env.geo)
  } catch (e) {
    // Blocked before this press: the browser won't ask again until it's allowed in its site settings.
    if (state === 'denied' && (e as { code?: number }).code === 1) throw new Error(t('lp.denied_settings'))
    throw e
  }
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
