/** Date/time input values use the home timezone, independently of the browser timezone. */
export function localDateTime(instant: string, zone: string): string {
  if (!/^\d{4}-\d{2}-\d{2}T.*(?:Z|[+-]\d{2}:\d{2})$/i.test(instant)) return ''
  const date = new Date(instant)
  if (!Number.isFinite(date.getTime())) return ''
  try {
    const parts = new Intl.DateTimeFormat('en-US', { timeZone: zone, calendar: 'iso8601', numberingSystem: 'latn',
      year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23',
    }).formatToParts(date)
    const get = (type: Intl.DateTimeFormatPartTypes) => parts.find(p => p.type === type)?.value ?? ''
    const fraction = instant.match(/\.([0-9]+)(?:Z|[+-]\d{2}:\d{2})$/i)?.[1]
    return `${get('year').padStart(4, '0')}-${get('month')}-${get('day')}T${get('hour')}:${get('minute')}:${get('second')}${fraction ? `.${fraction}` : ''}`
  } catch { return '' }
}
export function validOffset(value: string): boolean { return !value || /^(?:Z|[+-](?:[01][0-9]|2[0-3]):[0-5][0-9])$/.test(value) }
