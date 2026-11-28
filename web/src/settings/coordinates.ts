// Where the home is, from whatever people paste: "52.37313, 4.89031" (what Google Maps copies when you right-click a
// spot), a Google Maps, Apple Maps or OpenStreetMap link, degrees, minutes and seconds (52°22'23.3"N 4°53'25.1"E) or a
// geo: URI. The server reads them (crates/runewatt-server/src/coordinates.rs); this copy is for the demo house and to
// answer while typing. Their tests share the examples.

const NUM = String.raw`[-+]?\d+(?:\.\d+)?`

/** A map link: a place's own pin first, then the point a link asks for, then the map's center. */
const LINKS = [
  // Google Maps place: …/data=…!3d52.37!4d4.89
  new RegExp(String.raw`!3d(${NUM})!4d(${NUM})`),
  // ?q=52.37,4.89 (Google, Apple), ?ll= / ?sll= (Apple), ?query= / ?destination= (Google's API links), geo:52.37,4.89
  new RegExp(String.raw`(?:[?&](?:q|query|ll|sll|center|daddr|destination)=|\bgeo:)\s*(${NUM})\s*,\s*(${NUM})`, 'i'),
  // OpenStreetMap: ?mlat=52.37&mlon=4.89, then #map=15/52.37/4.89
  new RegExp(String.raw`[?&]mlat=(${NUM})&mlon=(${NUM})`),
  new RegExp(String.raw`#map=\d+(?:\.\d+)?/(${NUM})/(${NUM})`),
  // Google Maps view: …/@52.37,4.89,15z
  new RegExp(String.raw`@(${NUM}),(${NUM})`),
]

/** "52,3731 4,8903": decimal commas, as typed where that's the custom. */
const COMMA_DECIMALS = /^([-+]?\d+),(\d+)\s*[;\s]\s*([-+]?\d+),(\d+)$/

// The letter goes before each number ("N 52.37 E 4.89") or after it ("52.37 N 4.89 E"); which, the start tells.
const DMS = String.raw`([-+]?\d+(?:\.\d+)?)\s*(?:[°º˚]\s*)?(?:(\d+(?:\.\d+)?)\s*['′’]\s*)?(?:(\d+(?:\.\d+)?)\s*(?:"|″|”|'')\s*)?`
const BEFORE = new RegExp(String.raw`([NSEW])\s*${DMS}()`, 'gi')
const AFTER = new RegExp(String.raw`()${DMS}([NSEW])?`, 'gi')
const STARTS_WITH_LETTER = /^[NSEW]\s*\d/i
const BETWEEN = /^[\s,;/()[\]]*$/

/** Latitude and longitude, in degrees, rounded to 7 decimals (about a centimeter); null when it isn't a place. */
export function parseCoordinates(input: string): [number, number] | null {
  if (input.length > 4096) return null
  const s = input
    .trim()
    .replace(/[−–]/g, '-')
    .replace(/%2C/gi, ',')
    .replace(/%20/g, ' ')
    .replace(/%C2%B0/gi, '°')
  if (!s) return null
  const pair = fromLink(s) ?? fromCommaDecimals(s) ?? fromText(s)
  if (!pair) return null
  const [lat, lon] = pair
  if (!(lat >= -90 && lat <= 90 && lon >= -180 && lon <= 180)) return null
  const round = (x: number) => Math.round(x * 1e7) / 1e7 + 0
  return [round(lat), round(lon)]
}

/** As the setting shows it: "52.3731339, 4.8903147". */
export function formatCoordinates(lat: number, lon: number): string {
  return `${lat}, ${lon}`
}

function fromLink(s: string): [number, number] | null {
  for (const re of LINKS) {
    const m = re.exec(s)
    if (m) return [Number(m[1]), Number(m[2])]
  }
  return null
}

function fromCommaDecimals(s: string): [number, number] | null {
  const m = COMMA_DECIMALS.exec(s)
  return m ? [Number(`${m[1]}.${m[2]}`), Number(`${m[3]}.${m[4]}`)] : null
}

function fromText(s: string): [number, number] | null {
  const part = STARTS_WITH_LETTER.test(s) ? BEFORE : AFTER
  const parts: [number, string | null][] = []
  let last = 0
  for (const c of s.matchAll(part)) {
    if (c[0] === '') continue
    // Only separators between the numbers: "Amsterdam 52.37 4.89" isn't a place.
    if (!BETWEEN.test(s.slice(last, c.index))) return null
    last = c.index + c[0].length
    const deg = Number(c[2])
    const min = c[3] ? Number(c[3]) : 0
    const sec = c[4] ? Number(c[4]) : 0
    if (min >= 60 || sec >= 60 || ((c[3] || c[4]) && !Number.isInteger(deg))) return null
    const hemi = (c[1] || c[5] || '').toUpperCase() || null
    if (hemi && c[2]!.startsWith('-')) return null
    const size = Math.abs(deg) + min / 60 + sec / 3600
    const negative = c[2]!.startsWith('-') || hemi === 'S' || hemi === 'W'
    parts.push([negative ? -size : size, hemi])
  }
  if (!BETWEEN.test(s.slice(last)) || parts.length !== 2) return null
  const [[a, ha], [b, hb]] = parts as [[number, string | null], [number, string | null]]
  const isLat = (h: string | null) => (h ? h === 'N' || h === 'S' : null)
  const la = isLat(ha)
  const lb = isLat(hb)
  if (la !== null && la === lb) return null
  // E/W first: longitude first.
  if (la === false || lb === true) return [b, a]
  // Longitude first, as GeoJSON has it, shows when the first can't be a latitude.
  if (la === null && lb === null && Math.abs(a) > 90 && Math.abs(b) <= 90) return [b, a]
  return [a, b]
}
