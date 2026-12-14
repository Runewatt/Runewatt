import { locale, t } from '@/i18n'
import type { PluginStats } from './types'
import { relative } from '@/utils/time'

/** 1.2K, 34, 5.6M in the app's language. */
export function compactNumber(n: number): string {
  return new Intl.NumberFormat(locale.value, { notation: 'compact', maximumFractionDigits: 1 }).format(n)
}

export interface StatPart { key: string; text: string; title?: string }

/** The muted line under a plugin's summary: stars, forks, downloads and when it was last
 *  released, then the day those numbers were read (only when there are any). Our own plugins
 *  come with no popularity numbers, only the release date. */
export function statParts(stats: PluginStats | null | undefined): StatPart[] {
  if (!stats) return []
  const out: StatPart[] = []
  if (stats.stars != null) out.push({ key: 'stars', text: t('ps.stars', { n: compactNumber(stats.stars) }), title: t('ps.stars_t') })
  if (stats.forks) out.push({ key: 'forks', text: t('ps.forks', { count: stats.forks, n: compactNumber(stats.forks) }) })
  if (stats.downloads) out.push({ key: 'downloads', text: t('ps.downloads', { count: stats.downloads, n: compactNumber(stats.downloads) }), title: t('ps.downloads_t') })
  if (stats.latest_release_at) out.push({ key: 'released', text: t('ps.released', { when: relative(stats.latest_release_at, '') }) })
  const counted = stats.stars != null || stats.forks != null || stats.downloads != null
  if (counted && stats.as_of) {
    const date = new Date(`${stats.as_of}T00:00:00Z`)
    if (!Number.isNaN(date.getTime())) {
      out.push({ key: 'as_of', text: t('ps.as_of', { date: date.toLocaleDateString(locale.value, { month: 'short', day: 'numeric', timeZone: 'UTC' }) }) })
    }
  }
  return out
}
