const rtf = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' })

/** "in 6 days", "2 hours ago"; `empty` when there's no time. */
export function relative(iso: string | null, empty: string): string {
  if (!iso) return empty
  const diff = Date.parse(iso) - Date.now()
  const abs = Math.abs(diff)
  const steps: [number, Intl.RelativeTimeFormatUnit][] = [
    [60_000, 'second'],
    [3_600_000, 'minute'],
    [86_400_000, 'hour'],
    [86_400_000 * 30, 'day'],
    [86_400_000 * 365, 'month'],
    [Infinity, 'year'],
  ]
  const div: Record<string, number> = { second: 1000, minute: 60_000, hour: 3_600_000, day: 86_400_000, month: 86_400_000 * 30, year: 86_400_000 * 365 }
  const unit = steps.find(([limit]) => abs < limit)![1]
  return rtf.format(Math.round(diff / div[unit]!), unit)
}
