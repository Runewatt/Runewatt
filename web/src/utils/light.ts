import type { HassEntity } from '@/ha/types'

const COLOR_MODES = ['rgb', 'rgbw', 'rgbww', 'hs', 'xy'] as const
type ColorMode = typeof COLOR_MODES[number]
type RGB = [number, number, number]
const clamp = (v: number, max = 255) => Math.min(max, Math.max(0, v))
const rgb = (values: number[]): RGB => values.map(v => Math.round(clamp(v))) as RGB
const round = (v: number) => Math.round(v * 10000) / 10000

export function lightModes(e: HassEntity): string[] {
  const modes = e.attributes.supported_color_modes
  return Array.isArray(modes) ? modes.filter((v): v is string => typeof v === 'string') : []
}
export function colorMode(e: HassEntity): ColorMode | undefined {
  const modes = lightModes(e)
  const current = e.attributes.color_mode
  return COLOR_MODES.find(m => m === current && modes.includes(m)) ?? COLOR_MODES.find(m => modes.includes(m))
}
export function colorChannels(e: HassEntity, mode: string): number[] | undefined {
  const v = e.attributes[`${mode}_color`]
  const length = mode === 'rgb' ? 3 : mode === 'rgbw' ? 4 : mode === 'rgbww' ? 5 : 2
  return Array.isArray(v) && v.length === length && v.every((n, i) => typeof n === 'number' && Number.isFinite(n) && n >= 0 && n <= (mode === 'hs' ? (i === 0 ? 360 : 100) : mode === 'xy' ? 1 : 255)) ? v as number[] : undefined
}
function fromHS(h: number, s: number): RGB {
  const c = s / 100, x = c * (1 - Math.abs((h / 60) % 2 - 1)), m = 1 - c
  const segments = [[c, x, 0], [x, c, 0], [0, c, x], [0, x, c], [x, 0, c], [c, 0, x]]
  return rgb(segments[Math.floor((h % 360) / 60)]!.map(n => (n + m) * 255))
}
function fromXY(x: number, y: number): RGB {
  if (y === 0) return [255, 255, 255]
  const X = x / y, Z = (1 - x - y) / y
  const linear = [3.2406 * X - 1.5372 - 0.4986 * Z, -0.9689 * X + 1.8758 + 0.0415 * Z, 0.0557 * X - 0.204 + 1.057 * Z].map(n => Math.max(0, n))
  const max = Math.max(1, ...linear)
  return rgb(linear.map(n => { n /= max; return 255 * (n <= 0.0031308 ? 12.92 * n : 1.055 * n ** (1 / 2.4) - 0.055) }))
}
/** Approximate sRGB preview; the physical lamp's gamut can differ. */
export function lightHex(e: HassEntity): string {
  const mode = colorMode(e)
  const channels = mode && colorChannels(e, mode)
  const value: RGB = !channels ? [255, 255, 255] : mode === 'hs' ? fromHS(channels[0]!, channels[1]!) : mode === 'xy' ? fromXY(channels[0]!, channels[1]!) : rgb(channels.slice(0, 3))
  return '#' + value.map(n => n.toString(16).padStart(2, '0')).join('')
}
/** Send only a mode the device advertises, retaining its independent white channels. */
export function colorData(e: HassEntity, hex: string): Record<string, number[] | number> | undefined {
  const mode = colorMode(e)
  if (!mode || !/^#[\da-f]{6}$/i.test(hex)) return undefined
  const values = [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16)) as RGB
  if (values.every(n => n === 0)) return { brightness: 0 }
  if (mode.startsWith('rgb')) {
    const count = mode === 'rgbw' ? 1 : mode === 'rgbww' ? 2 : 0
    const extra = colorChannels(e, mode)?.slice(3) ?? Array(count).fill(0)
    return { [`${mode}_color`]: [...values, ...extra] }
  }
  const [r, g, b] = values.map(n => n / 255) as RGB
  if (mode === 'hs') {
    const max = Math.max(r, g, b), min = Math.min(r, g, b), delta = max - min
    const h = delta === 0 ? 0 : 60 * (max === r ? ((g - b) / delta + 6) % 6 : max === g ? (b - r) / delta + 2 : (r - g) / delta + 4)
    return { hs_color: [round(h), round(max === 0 ? 0 : delta / max * 100)] }
  }
  const linear = [r, g, b].map(n => n > 0.04045 ? ((n + 0.055) / 1.055) ** 2.4 : n / 12.92)
  const X = 0.4124 * linear[0]! + 0.3576 * linear[1]! + 0.1805 * linear[2]!
  const Y = 0.2126 * linear[0]! + 0.7152 * linear[1]! + 0.0722 * linear[2]!
  const Z = 0.0193 * linear[0]! + 0.1192 * linear[1]! + 0.9505 * linear[2]!
  const total = X + Y + Z
  return { xy_color: total ? [round(X / total), round(Y / total)] : [0.3127, 0.329] }
}
