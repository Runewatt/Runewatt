// How gauge cards draw their value (themes/schema.ts METER_STYLES): the dashboard's canvas
// provides its theme's choice, a card's own `style` option wins. The pure parts (the value's
// place on the scale, severity, color, lit segments and ticks) live here for the tests.
import { computed, inject, type ComputedRef, type InjectionKey } from 'vue'
import { METER_STYLES, type MeterStyle, type Theme } from '@/themes/schema'
import type { HassEntity } from '@/ha/types'
import type { CardOptions, DashboardTheme } from './types'
import { normalizeHex } from './theme'
import * as rules from '@/generated/dashboards'

export const METER_STYLE: InjectionKey<ComputedRef<MeterStyle>> = Symbol('meter-style')

/**
 * Which end of a gauge's scale is bad (dashboard_gauge.rs), or `none` for a gauge
 * that never warns. Unset, an entity that reports its own `low` level (ink, toner) warns at it.
 */
export const SEVERITY_ENDS = rules.SEVERITY_ENDS
export type SeverityEnd = (typeof SEVERITY_ENDS)[number]
/** A gauge's `color` naming the entity's own color attribute instead of a hex color. */
export const ENTITY_COLOR = rules.ENTITY_COLOR
/** LED cells in a segmented meter. */
export const METER_CELLS = 20
/** The sweep of the arc and tick meters, in degrees, centered on the top. */
export const METER_SWEEP = 240

const isMeterStyle = (x: unknown): x is MeterStyle => (METER_STYLES as readonly unknown[]).includes(x)

/**
 * The default a theme gives: a pinned app theme's `widgets.meter`, a dashboard theme's
 * `effects.meter`, else the active app theme's; `arc` when none picks.
 */
export function themeMeterStyle(fixedApp: Pick<Theme, 'widgets'> | undefined, dashTheme: Pick<DashboardTheme, 'effects'> | null | undefined, appTheme: Pick<Theme, 'widgets'> | undefined): MeterStyle {
  const pick = fixedApp ? fixedApp.widgets?.meter : dashTheme ? dashTheme.effects?.meter : appTheme?.widgets?.meter
  return isMeterStyle(pick) ? pick : 'arc'
}

/** The style a card draws in: its own `style` option, else the theme's. */
export function meterStyle(own: unknown, theme: MeterStyle): MeterStyle {
  return isMeterStyle(own) ? own : theme
}

/** The style a gauge card draws in, read from the canvas's theme. */
export function useMeterStyle(options: () => CardOptions | undefined): ComputedRef<MeterStyle> {
  const theme = inject(METER_STYLE, computed<MeterStyle>(() => 'arc'))
  return computed(() => meterStyle(options()?.style, theme.value))
}

/** Where `value` sits between `min` and `max`, 0–1 (0 for a reading that isn't a number). */
export function meterFrac(value: number, min: number, max: number): number {
  if (!Number.isFinite(value) || !(max > min)) return 0
  return Math.max(0, Math.min(1, (value - min) / (max - min)))
}

/** How many of `n` cells are lit: any reading above the bottom lights at least one. */
export function litCells(frac: number, n = METER_CELLS): number {
  if (!(frac > 0)) return 0
  return Math.max(1, Math.min(n, Math.round(frac * n)))
}

/** A number attribute of the entity, if it has one. */
function numAttr(entity: HassEntity | undefined, key: string): number | undefined {
  const x = entity?.attributes?.[key]
  const n = typeof x === 'number' ? x : typeof x === 'string' && x.trim() !== '' ? Number(x) : NaN
  return Number.isFinite(n) ? n : undefined
}

export type Severity = 'ok' | 'warn' | 'danger'

/** The end of the scale that is bad for this card: its own `severity`, else a low end when the entity reports a `low` level. */
export function severityEnd(o: Pick<CardOptions, 'severity'> | undefined, entity?: HassEntity): 'low' | 'high' | null {
  const end = o?.severity ?? (numAttr(entity, 'low') !== undefined ? 'low' : undefined)
  return end === 'low' || end === 'high' ? end : null
}

/**
 * How bad a reading is, when the card says which end of the scale is bad (`severity`), or the
 * entity reports its own `low` level. It warns past `warn` (else that `low` level for a low end,
 * else a fifth of the way in from that end) and is in danger past `danger` (else half the way
 * from the warning to the end of the scale).
 */
export function severityOf(value: number, o: Pick<CardOptions, 'severity' | 'warn' | 'danger' | 'min' | 'max'> | undefined, entity?: HassEntity): Severity {
  const end = severityEnd(o, entity)
  if (!end || !Number.isFinite(value)) return 'ok'
  const lo = o?.min ?? 0
  const hi = o?.max ?? 100
  const warn = o?.warn ?? (end === 'low' ? numAttr(entity, 'low') : undefined) ?? (end === 'low' ? lo + (hi - lo) * 0.2 : hi - (hi - lo) * 0.2)
  const danger = o?.danger ?? (end === 'low' ? lo + (warn - lo) / 2 : warn + (hi - warn) / 2)
  if (end === 'low') return value <= danger ? 'danger' : value <= warn ? 'warn' : 'ok'
  return value >= danger ? 'danger' : value >= warn ? 'warn' : 'ok'
}

/** The entity's own color (a `color` attribute in hex, like an ink cartridge's), normalized. */
export function entityColor(entity: HassEntity | undefined): string | null {
  return normalizeHex(entity?.attributes?.color, false)
}

/**
 * The meter's color: the theme's warn or danger color for a bad reading, else the color band the
 * value is in, else the card's own color (a hex, or the entity's), else the theme's gauge-fill.
 * `custom` says the color is the user's, which may be as dark as the card (black ink).
 */
export function meterColor(value: number, o: CardOptions | undefined, entity?: HassEntity): { color: string; severity: Severity; custom: boolean } {
  const severity = severityOf(value, o, entity)
  if (severity !== 'ok') return { color: `var(--${severity})`, severity, custom: false }
  const bands = [...(o?.bands ?? [])].sort((a, b) => a.from - b.from)
  let band: string | null = null
  for (const b of bands) if (value >= b.from) band = b.color
  if (band) return { color: band, severity, custom: true }
  const own = o?.color === ENTITY_COLOR ? entityColor(entity) : normalizeHex(o?.color, false)
  if (own) return { color: own, severity, custom: true }
  return { color: 'var(--gauge-fill)', severity, custom: false }
}

/** Angles in degrees (0 at the top, clockwise) of `n` ticks evenly across the meter's sweep. */
export function tickAngles(n: number, sweep = METER_SWEEP): number[] {
  if (n < 2) return [0]
  return Array.from({ length: n }, (_, i) => -sweep / 2 + (sweep * i) / (n - 1))
}

/** How many ticks are lit for a fraction: the same rule as cells. */
export const litTicks = litCells
