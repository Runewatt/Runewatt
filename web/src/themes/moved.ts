// App themes that used to be built in and now ship as official theme packs (plugins/themes/<id>).
// Their ids are unchanged, so a saved choice maps 1:1 to the pack's theme. Until the pack is
// installed the closest built-in theme of the same scheme stands in (`fallback`), and
// themes/packSync.ts installs the pack from the official catalog when it can.

export interface MovedTheme {
  /** The official theme pack that carries it now. */
  pack: string
  scheme: 'light' | 'dark'
  /** Its name, for the notice shown while the pack isn't installed. */
  name: string
  /** The built-in theme shown meanwhile. */
  fallback: string
}

export const MOVED_THEMES: Record<string, MovedTheme> = {
  deco: { pack: 'runewatt.theme_deco', scheme: 'dark', name: 'Deco', fallback: 'nocturne-jade' },
  bauhaus: { pack: 'runewatt.theme_bauhaus', scheme: 'light', name: 'Bauhaus', fallback: 'signal' },
  letterpress: { pack: 'runewatt.theme_letterpress', scheme: 'light', name: 'Letterpress', fallback: 'meadow-harvest' },
  teletext: { pack: 'runewatt.theme_teletext', scheme: 'dark', name: 'Teletext', fallback: 'phosphor' },
  memphis: { pack: 'runewatt.theme_memphis', scheme: 'light', name: 'Memphis', fallback: 'brutal' },
  atomic: { pack: 'runewatt.theme_atomic', scheme: 'dark', name: 'Atomic', fallback: 'classic-hearth' },
  millennium: { pack: 'runewatt.theme_millennium', scheme: 'dark', name: 'Millennium', fallback: 'frosted' },
  cottage: { pack: 'runewatt.theme_cottage', scheme: 'light', name: 'Cottage', fallback: 'meadow-blossom' },
  swiss: { pack: 'runewatt.theme_swiss', scheme: 'light', name: 'Swiss', fallback: 'signal' },
  diner: { pack: 'runewatt.theme_diner', scheme: 'light', name: 'Diner', fallback: 'lido' },
  solarpunk: { pack: 'runewatt.theme_solarpunk', scheme: 'light', name: 'Solarpunk', fallback: 'meadow' },
}

export function movedTheme(id: string): MovedTheme | undefined {
  return Object.hasOwn(MOVED_THEMES, id) ? MOVED_THEMES[id] : undefined
}
