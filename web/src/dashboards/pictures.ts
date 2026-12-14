/**
 * The picture library's uploads: a picture picked, dropped or pasted onto an image card's Picture field goes to
 * `runewatt/dashboards/pictures/upload` as base64, the way area photos do (src/ha/areaPhotos.ts). The server decodes
 * and re-encodes every one like theme-pack artwork (1920 px at most, no metadata, never SVG), so a picture that fits is
 * sent as it is. One too big for a message, or bigger than the server decodes, is shrunk here first, keeping its
 * transparency where the browser can.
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

export function isPictureFile(file: Blob): boolean {
  return PICTURE_TYPES.includes(file.type)
}

/** The first picture among dropped or pasted files, or why there's none. */
export function firstPicture(files: Iterable<File> | null | undefined): File | null {
  for (const f of files ?? []) if (isPictureFile(f)) return f
  return null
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
