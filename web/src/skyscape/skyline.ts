// The real land around the home, from the server (`runewatt/geo/skyline`, which reads public
// elevation maps), for the sky's hills. Without it (maps turned off, no location, an older
// server) the hills are made up.

/** Far, middle and near land, every half degree of bearing. */
export const SKYLINE_FLOATS = 3 * 720

export interface Skyline {
  lat: number
  lon: number
  step: number
  layers: number[][]
}

/** Where the hills come from: the real land, made up because online maps are off, or made up for another reason. */
export type LandSource = 'real' | 'off' | 'made'

interface Conn {
  sendMessagePromise<T>(cmd: { type: string }): Promise<T>
}

/** The skyline as the renderer takes it, or null when it isn't whole. */
export function packSkyline(s: Skyline | null | undefined): Float32Array | null {
  const layers = s?.layers
  if (!Array.isArray(layers) || layers.length !== 3) return null
  const out = new Float32Array(SKYLINE_FLOATS)
  for (let i = 0; i < 3; i++) {
    const l = layers[i]
    if (!Array.isArray(l) || l.length !== 720 || !l.every((v) => typeof v === 'number' && Number.isFinite(v))) return null
    out.set(l, i * 720)
  }
  return out
}

let kept: { key: string; heights: Float32Array | null; source: LandSource } | null = null

/** The land around the home at `lat`, `lon`: asked for once per place (a failure is asked again next time). */
export async function loadSkyline(conn: Conn, lat: number, lon: number): Promise<{ heights: Float32Array | null; source: LandSource }> {
  const key = `${lat.toFixed(3)},${lon.toFixed(3)}`
  if (kept?.key === key) return kept
  try {
    const heights = packSkyline(await conn.sendMessagePromise<Skyline | null>({ type: 'runewatt/geo/skyline' }))
    kept = { key, heights, source: heights ? 'real' : 'made' }
    return kept
  } catch (e) {
    const code = (e as { code?: unknown } | null)?.code
    if (code === 'not_allowed' || code === 'unknown_command') {
      kept = { key, heights: null, source: code === 'not_allowed' ? 'off' : 'made' }
      return kept
    }
    return { heights: null, source: 'made' }
  }
}

/** Forget what was loaded (for tests). */
export function forgetSkyline() {
  kept = null
}
