/** Small subsequence fuzzy matcher: rewards word starts and contiguous runs. Returns -1 for no match. */
export function fuzzyScore(query: string, text: string): number {
  const q = query.toLowerCase().trim()
  if (!q) return 0
  const t = text.toLowerCase()
  if (t.includes(q)) return 1000 - t.indexOf(q) * 2 + (t.startsWith(q) ? 200 : 0)
  let score = 0
  let ti = 0
  let run = 0
  for (const ch of q) {
    if (ch === ' ') continue
    const idx = t.indexOf(ch, ti)
    if (idx === -1) return -1
    const wordStart = idx === 0 || t[idx - 1] === ' ' || t[idx - 1] === '.' || t[idx - 1] === '_'
    run = idx === ti ? run + 1 : 0
    score += 10 + (wordStart ? 15 : 0) + run * 5 - Math.min(idx - ti, 10)
    ti = idx + 1
  }
  return score
}
