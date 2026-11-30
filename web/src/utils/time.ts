import { locale, t } from '@/i18n'

const formats = new Map<string, Intl.RelativeTimeFormat>()
/** "yesterday", "in 6 days", "2 hours ago" ("2 hr. ago" short), in the app's language. */
export function rtf(style: Intl.RelativeTimeFormatStyle = 'long'): Intl.RelativeTimeFormat {
  const key = `${locale.value} ${style}`
  let f = formats.get(key)
  if (!f) formats.set(key, (f = new Intl.RelativeTimeFormat(locale.value, { numeric: 'auto', style })))
  return f
}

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
  return rtf().format(Math.round(diff / div[unit]!), unit)
}

/** When something was, for a sentence: "at 9:42 PM" today, "on Nov 28 at 9:42 PM" before. */
export function atTime(ms: number, now = Date.now()): string {
  const d = new Date(ms)
  const time = d.toLocaleTimeString(locale.value, { hour: 'numeric', minute: '2-digit' })
  if (d.toDateString() === new Date(now).toDateString()) return t('time.at', { time })
  const day = d.toLocaleDateString(locale.value, { month: 'short', day: 'numeric', ...(d.getFullYear() === new Date(now).getFullYear() ? {} : { year: 'numeric' }) })
  return t('time.on_at', { day, time })
}
