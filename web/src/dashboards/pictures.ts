/**
 * The picture library's uploads: a picture picked, dropped or pasted onto an image card's Picture field goes to
 * `runewatt/dashboards/pictures/upload` as base64, the way area photos do (src/ha/areaPhotos.ts). The server decodes
 * and re-encodes every one like theme-pack artwork (1920 px at most, no metadata, never SVG), so a picture that fits is
 * sent as it is. One too big for a message, or bigger than the server decodes, is shrunk here first, keeping its
 * transparency where the browser can.
 *
 * A floor plan's Picture field also takes SVG drawings. The server never does, so an SVG is drawn here instead: it is
 * loaded as an `<img>` from a blob: URL (an image runs no script and loads nothing from elsewhere), painted onto a
 * canvas at 1920 px on its long edge and sent as the PNG that makes. What the server stores and every reader is served
 * is that PNG; the SVG itself never leaves this browser.
 */

/** What the file picker offers and drops and pastes take; the server takes only these (never SVG). */
export const PICTURE_TYPES = ['image/jpeg', 'image/png', 'image/webp']
/** Files up to this size go as they are (base64 of it stays well inside one WebSocket message). */
export const SEND_AS_IS = 2_500_000
/** The largest side the server decodes. */
export const SERVER_MAX_DIM = 4096
/** The long edge a picture is shrunk to here when it must be (the server's own). */
export const SHRINK_TO = 1920

export class PictureError extends Error {
  constructor(public reason: 'type' | 'unreadable') {
    super(reason)
  }
}

/** A drawing a floor plan takes besides pictures, made into a PNG here before it's sent. */
export const SVG_TYPE = 'image/svg+xml'
/** The largest SVG file read (a plan drawing is far smaller; bigger is refused as unreadable). */
export const SVG_MAX_BYTES = 5_000_000

export function isPictureFile(file: Blob, svg = false): boolean {
  return PICTURE_TYPES.includes(file.type) || (svg && isSvgFile(file))
}

export function isSvgFile(file: Blob): boolean {
  return file.type === SVG_TYPE || (!file.type && /\.svg$/i.test((file as File).name ?? ''))
}

/** The first picture among dropped or pasted files (SVG drawings too, when `svg`), or null. */
export function firstPicture(files: Iterable<File> | null | undefined, svg = false): File | null {
  for (const f of files ?? []) if (isPictureFile(f, svg)) return f
  return null
}

/**
 * The size an SVG is drawn at: its own shape (from `viewBox`, else `width` and `height` in plain numbers or px) with
 * the long edge at {@link SHRINK_TO}; 4:3 when it says nothing usable.
 */
export function svgDrawSize(text: string): { width: number; height: number } {
  const root = /<svg\b[^>]*>/i.exec(text)?.[0] ?? ''
  const attr = (name: string) => new RegExp(`\\s${name}\\s*=\\s*["']([^"']*)["']`, 'i').exec(root)?.[1]
  let w = 0
  let h = 0
  const box = attr('viewBox')?.trim().split(/[\s,]+/).map(Number)
  if (box && box.length === 4 && box.every(Number.isFinite)) [w, h] = [box[2]!, box[3]!]
  if (!(w > 0 && h > 0)) {
    const len = (v: string | undefined) => (v && /^\s*[\d.]+\s*(px)?\s*$/i.test(v) ? parseFloat(v) : 0)
    ;[w, h] = [len(attr('width')), len(attr('height'))]
  }
  if (!(w > 0 && h > 0)) [w, h] = [4, 3]
  const ratio = Math.min(Math.max(w / h, 1 / 8), 8)
  return ratio >= 1
    ? { width: SHRINK_TO, height: Math.max(1, Math.round(SHRINK_TO / ratio)) }
    : { width: Math.max(1, Math.round(SHRINK_TO * ratio)), height: SHRINK_TO }
}

/** Draw an SVG as a PNG (see the top of this file). Anything the browser can't draw is {@link PictureError} unreadable. */
export async function rasterizeSvg(file: Blob): Promise<Blob> {
  if (file.size > SVG_MAX_BYTES) throw new PictureError('unreadable')
  const { width, height } = svgDrawSize(await file.text())
  // A blob typed as SVG whatever the file said, so the <img> draws it as one.
  const url = URL.createObjectURL(new Blob([file], { type: SVG_TYPE }))
  try {
    const img = new Image()
    img.decoding = 'async'
    await new Promise<void>((resolve, reject) => {
      img.onload = () => resolve()
      img.onerror = () => reject(new PictureError('unreadable'))
      img.src = url
    })
    const canvas = document.createElement('canvas')
    canvas.width = width
    canvas.height = height
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new PictureError('unreadable')
    ctx.drawImage(img, 0, 0, width, height)
    // A canvas the browser won't read back (some refuse SVG with foreignObject) throws here: unreadable too.
    const out = await toBlob(canvas, 'image/png')
    if (!out) throw new PictureError('unreadable')
    return out
  } catch (e) {
    throw e instanceof PictureError ? e : new PictureError('unreadable')
  } finally {
    URL.revokeObjectURL(url)
  }
}

/** A picture's name from its file name: "IMG_2041.jpg" → "IMG_2041". Pasted pictures (named "image.png") get none. */
export function nameFromFile(file: Blob): string {
  const name = (file as File).name ?? ''
  if (!name || /^image\.(png|jpe?g|webp)$/i.test(name)) return ''
  return name.replace(/\.[a-z0-9]{2,5}$/i, '').replace(/[_\s]+/g, ' ').trim().slice(0, 60)
}

function toBase64(buf: Uint8Array): string {
  let bin = ''
  for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
  return btoa(bin)
}

const toBlob = (canvas: HTMLCanvasElement, type: string, quality?: number) =>
  new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, quality))

/** Shrink a picture to {@link SHRINK_TO}: WebP (keeps transparency) where the browser writes it, else PNG or JPEG. */
async function shrink(file: Blob, bitmap: ImageBitmap): Promise<Blob> {
  const scale = Math.min(1, SHRINK_TO / Math.max(bitmap.width, bitmap.height))
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.round(bitmap.width * scale))
  canvas.height = Math.max(1, Math.round(bitmap.height * scale))
  const ctx = canvas.getContext('2d')
  if (!ctx) throw new PictureError('unreadable')
  const flat = file.type === 'image/jpeg'
  if (flat) {
    ctx.fillStyle = '#fff'
    ctx.fillRect(0, 0, canvas.width, canvas.height)
  }
  ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height)
  let out = flat ? await toBlob(canvas, 'image/jpeg', 0.9) : await toBlob(canvas, 'image/webp', 0.92)
  if (out && out.size > SEND_AS_IS) {
    // Still too big (or the browser wrote a PNG): a JPEG, on white, always fits.
    ctx.globalCompositeOperation = 'destination-over'
    ctx.fillStyle = '#fff'
    ctx.fillRect(0, 0, canvas.width, canvas.height)
    out = await toBlob(canvas, 'image/jpeg', 0.88)
  }
  if (!out) throw new PictureError('unreadable')
  return out
}

/** A picked, dropped or pasted picture as the base64 the server takes. */
export async function encodePicture(file: Blob): Promise<string> {
  if (isSvgFile(file)) file = await rasterizeSvg(file)
  if (!isPictureFile(file)) throw new PictureError('type')
  let send: Blob = file
  if (typeof createImageBitmap === 'function') {
    let bitmap: ImageBitmap
    try {
      bitmap = await createImageBitmap(file, { imageOrientation: 'from-image' })
    } catch {
      throw new PictureError('unreadable')
    }
    try {
      if (file.size > SEND_AS_IS || Math.max(bitmap.width, bitmap.height) > SERVER_MAX_DIM) send = await shrink(file, bitmap)
    } finally {
      bitmap.close()
    }
  } else if (file.size > SEND_AS_IS) {
    throw new PictureError('unreadable')
  }
  return toBase64(new Uint8Array(await send.arrayBuffer()))
}
