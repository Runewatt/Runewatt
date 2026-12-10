import type { HassEntity } from '@/ha/types'

/** Home Assistant's fan feature bits (`supported_features`). */
export const FAN = {
  SET_SPEED: 1,
  OSCILLATE: 2,
  DIRECTION: 4,
  PRESET_MODE: 8,
  TURN_OFF: 16,
  TURN_ON: 32,
} as const

/** Whether the fan says it can. One that reports no features is a plain on-off fan, unless it
 * reports a percentage, which means it has speeds. */
export function fanCan(e: HassEntity, bit: number): boolean {
  const f = e.attributes.supported_features
  if (f == null) return bit === FAN.SET_SPEED ? typeof e.attributes.percentage === 'number' : false
  return (Number(f) & bit) !== 0
}

/** The fan's speed, 0-100: 0 while it's off. */
export function fanPct(e: HassEntity): number {
  if (e.state !== 'on') return 0
  const p = e.attributes.percentage
  return typeof p === 'number' && Number.isFinite(p) ? Math.min(100, Math.max(0, p)) : 100
}

/** How far apart its speeds are, in percent: 1 when it says nothing. */
export function fanStep(e: HassEntity): number {
  const s = Number(e.attributes.percentage_step)
  return Number.isFinite(s) && s > 0 && s <= 100 ? s : 1
}

/** How many speeds it has, when there are few enough to name (2 to 10). */
export function fanSpeeds(e: HassEntity): number | null {
  const count = Number(e.attributes.speed_count)
  const n = Number.isFinite(count) && count > 0 ? Math.round(count) : Math.round(100 / fanStep(e))
  return n >= 2 && n <= 10 ? n : null
}

/** The speed (1..n) a percentage is at, for a fan with n speeds; 0 when off. */
export function speedOf(pct: number, n: number): number {
  return pct <= 0 ? 0 : Math.min(n, Math.max(1, Math.ceil((pct / 100) * n - 1e-6)))
}
