// Theme text: a brand at the top of the navigation rail, a subtitle under the page headline,
// and the color of a dashboard headline's marked span. The theme carries the words and the
// color; which span of a title is marked is the dashboard's own data (`title_mark`), so a
// person's title and a theme's styling stay apart. Everything here is drawn as text nodes.
// Checked the same way by runewatt-pkg theme_text.rs.
import type { ComputedRef, InjectionKey } from 'vue'

/** The theme text that applies on a dashboard (`DashboardCanvas` provides it). */
export interface ThemeText {
  brand?: string
  subtitle?: string
  mark?: string
}

export const THEME_TEXT: InjectionKey<ComputedRef<ThemeText | undefined>> = Symbol('theme-text')

// Controls, bidirectional marks, embeddings and isolates, line and paragraph separators, and
// the byte-order mark: characters that hide or reorder the text around them.
// eslint-disable-next-line no-control-regex
const HIDDEN = /[\u0000-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069\u2028\u2029\ufeff]/

/** Plain text on one line: 1 to `max` characters, no spaces at either end, and nothing hidden. */
export function isPlainText(s: unknown, max: number): s is string {
  if (typeof s !== 'string') return false
  const n = [...s].length
  return n >= 1 && n <= max && s.trim() === s && !HIDDEN.test(s)
}

/**
 * A title split around the first place its marked span occurs, or null when there is no mark or
 * the title doesn't contain it (a renamed dashboard keeps its mark, which then marks nothing).
 */
export function splitTitle(title: string, mark: string | undefined): [string, string, string] | null {
  if (!mark) return null
  const at = title.indexOf(mark)
  return at < 0 ? null : [title.slice(0, at), mark, title.slice(at + mark.length)]
}
