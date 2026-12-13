/**
 * Area photos: one picture per area (`picture: "photo:<sha256>"`), kept by the server as a
 * re-encoded JPEG and read with `runewatt/areas/photo`. Shown as blob URLs (the CSP allows no
 * other image sources), cached by photo id: the same id is always the same picture.
 */
import { shallowReactive } from 'vue'
import { useHass } from '@/stores/hass'
import type { AreaRegistryEntry } from './types'

const urls = shallowReactive(new Map<string, string>())
const pending = new Set<string>()

/** The longest edge an upload is shrunk to before it's sent. */
export const UPLOAD_LONG_EDGE = 1600
/** What the file picker offers; the server takes only these (never SVG). */
export const PHOTO_TYPES = 'image/jpeg,image/png,image/webp'

export function photoIdOf(picture: string | null | undefined): string | null {
  const m = /^photo:([0-9a-f]{64})$/.exec(picture ?? '')
  return m ? m[1]! : null
}

export function hasPhoto(area: Pick<AreaRegistryEntry, 'picture'> | null | undefined): boolean {
  return photoIdOf(area?.picture) !== null
}

function blobUrl(b64: string): string {
  const bin = atob(b64)
  const bytes = new Uint8Array(bin.length)
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i)
  return URL.createObjectURL(new Blob([bytes], { type: 'image/jpeg' }))
}

/** An area's photo as a blob URL: null when it has none, or while it loads (this is reactive). */
export function areaPhotoUrl(area: Pick<AreaRegistryEntry, 'area_id' | 'picture'> | null | undefined): string | null {
  const id = photoIdOf(area?.picture)
  if (!area || !id) return null
  const have = urls.get(id)
  if (have) return have
  const hass = useHass()
  const c = hass.conn
  if (!c || pending.has(id)) return null
  pending.add(id)
  c.sendMessagePromise<{ photo_id: string; data: string }>({ type: 'runewatt/areas/photo', area_id: area.area_id })
    .then((p) => {
      if (p.photo_id === id && !urls.has(id)) urls.set(id, blobUrl(p.data))
    })
    .catch(() => {})
    .finally(() => pending.delete(id))
  return null
}

/** Shrink a picked picture to {@link UPLOAD_LONG_EDGE} and re-encode it as a JPEG, base64. */
export async function shrinkPhoto(file: Blob): Promise<string> {
  if (!PHOTO_TYPES.split(',').includes(file.type)) throw new Error('type')
  const bitmap = await createImageBitmap(file, { imageOrientation: 'from-image' })
  const scale = Math.min(1, UPLOAD_LONG_EDGE / Math.max(bitmap.width, bitmap.height))
  const w = Math.max(1, Math.round(bitmap.width * scale))
  const h = Math.max(1, Math.round(bitmap.height * scale))
  const canvas = document.createElement('canvas')
  canvas.width = w
  canvas.height = h
  const ctx = canvas.getContext('2d')
  if (!ctx) throw new Error('canvas')
  // Transparency goes onto white, as the server would.
  ctx.fillStyle = '#fff'
  ctx.fillRect(0, 0, w, h)
  ctx.drawImage(bitmap, 0, 0, w, h)
  bitmap.close()
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.86))
  if (!blob) throw new Error('encode')
  const buf = new Uint8Array(await blob.arrayBuffer())
  let bin = ''
  for (let i = 0; i < buf.length; i += 0x8000) bin += String.fromCharCode(...buf.subarray(i, i + 0x8000))
  return btoa(bin)
}
