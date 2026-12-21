// How wide a card is when its section is narrower than it was laid out for (a section beside
// another, a tablet, a phone). Each card keeps about its share of the row, at a width that
// divides the row evenly, so a row of tiles doesn't end in a gap: two tiles of six columns in a
// three-column section are one each, three to a row, not two each with a third left over. A card
// never goes below what it reads well at (a player or a thermostat needs room for its controls).

/** A column's least width and the gap between columns, as sections lay their grids out. */
export const COL_PX = 150
export const GAP_PX = 12

/** Least width, in px, by kind of card; a kind not named fits one column. */
const MIN_PX: Record<string, number> = {
  media: 300,
  climate: 300,
  chart: 260,
  weather: 260,
  map: 260,
  calendar: 260,
  'alarm-panel': 260,
  todo: 240,
  people: 200,
  floorplan: 260,
  'power-flow': 260,
  device: 220,
  list: 240,
  logbook: 240,
  'coming-up': 240,
  glance: 240,
  slideshow: 220,
  area: 220,
  'button-row': 220,
}

/** The kind a card is sized as: its type, or for a tile, what its entity is. */
export function kindOf(type: string, entity?: string): string {
  if (type !== 'tile' || !entity) return type
  const domain = entity.split('.')[0]
  return domain === 'media_player' ? 'media' : domain === 'climate' ? 'climate' : 'tile'
}

/** Columns a card of `kind` needs at least, in a section of `cols` columns. */
export function minCols(kind: string, cols: number): number {
  const px = MIN_PX[kind] ?? 0
  return Math.min(cols, Math.max(1, Math.ceil((px + GAP_PX) / (COL_PX + GAP_PX))))
}

/** The columns a card `w` wide, laid out for `design` columns, spans in `cols`. */
export function fitWidth(w: number, design: number, cols: number, kind: string): number {
  const own = Math.max(1, Math.round(w))
  if (cols >= design) return Math.min(own, cols)
  const target = (own * cols) / design
  const least = minCols(kind, cols)
  let best = cols
  for (let d = 1; d <= cols; d++) {
    if (cols % d || d < least) continue
    // Nearest the card's share; between two as near, the wider.
    if (Math.abs(d - target) < Math.abs(best - target) || (Math.abs(d - target) === Math.abs(best - target) && d > best)) best = d
  }
  return best
}
