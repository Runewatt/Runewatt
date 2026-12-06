// A chart as words and as a table, for people who can't see the line: what a screen reader says for a chart, and
// the rows of the table shown (or kept for screen readers) beside it.
import { locale, t } from '@/i18n'
import { formatNumber } from '@/utils/entity'

export type Point = { t: number; v: number }
export type Series = { name: string; unit: string; points: Point[] }

/** A reading with its unit ("21.4 °C", "38%"), in the app's language. */
export function reading(v: number, unit: string): string {
  const n = formatNumber(v, unit)
  if (!unit) return n
  return unit === '%' ? `${n}%` : `${n} ${unit}`
}

/** A clock time, with the day when the chart covers more than one. */
export function chartTime(at: number, span: number): string {
  const opts: Intl.DateTimeFormatOptions = span > 86_400_000 ? { weekday: 'short', hour: 'numeric', minute: '2-digit' } : { hour: 'numeric', minute: '2-digit' }
  return new Date(at).toLocaleString(locale.value, opts)
}

/** One line in words: "Now 21.4 °C, low 19.8 °C, high 22.1 °C, since 08:00". Empty with no readings. */
export function seriesSummary(points: Point[], unit: string, span?: number): string {
  if (!points.length) return ''
  let lo = Infinity
  let hi = -Infinity
  for (const p of points) {
    lo = Math.min(lo, p.v)
    hi = Math.max(hi, p.v)
  }
  const first = points[0]!.t
  const last = points[points.length - 1]!
  return t('ch.summary', {
    now: reading(last.v, unit),
    lo: reading(lo, unit),
    hi: reading(hi, unit),
    since: chartTime(first, span ?? last.t - first),
  })
}

/** Several series in words, each named. */
export function chartSummary(series: Series[], span?: number): string {
  return series
    .filter((s) => s.points.length)
    .map((s) => t('ch.named', { name: s.name, summary: seriesSummary(s.points, s.unit, span) }))
    .join('. ')
}

export type Row = { at: number; label: string; values: (number | null)[] }

/**
 * The table's rows: the time from `from` to `to` cut into `rows` equal periods, each with every series' average over
 * it (null where a series has no reading then). Empty periods at the start (before any reading) are left out.
 */
export function tableRows(series: Series[], from: number, to: number, rows = 24): Row[] {
  const span = Math.max(1, to - from)
  const step = span / rows
  const out: Row[] = []
  for (let r = 0; r < rows; r++) {
    const start = from + r * step
    const end = r === rows - 1 ? to + 1 : start + step
    const values = series.map((s) => {
      let sum = 0
      let n = 0
      for (const p of s.points) {
        if (p.t >= start && p.t < end) {
          sum += p.v
          n++
        }
      }
      return n ? sum / n : null
    })
    if (!out.length && values.every((v) => v === null)) continue
    out.push({ at: start, label: chartTime(start, span), values })
  }
  return out
}
