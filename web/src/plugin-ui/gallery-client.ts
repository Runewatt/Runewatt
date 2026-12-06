import { checkImage } from './images'
import { readJob, type PluginUi } from '../../../sdk/ui'

export interface Artwork { content_id: string; category_id?: string; image_date?: string; width?: number; height?: number }
type Sender = Pick<PluginUi, 'call'>
export function encode(bytes: Uint8Array) {
  let text = ''
  for (const byte of bytes) text += String.fromCharCode(byte)
  return btoa(text)
}

/** Chunked calls stay below plugin JSON limits. The plugin owns the job, not this browser. */
export class GalleryClient {
  constructor(private connection: Sender, readonly entityId: string, private signal: AbortSignal, private bindings: Record<string,string>) {}
  async call<T>(service: string, data: Record<string, unknown>): Promise<T> {
    this.signal.throwIfAborted()
    const result = await this.connection.call<T>(this.bindings[service]!, data)
    this.signal.throwIfAborted()
    return result
  }
  async request<T = Record<string, unknown>>(action: string, data: Record<string, unknown> = {}): Promise<T> {
    const { job_id } = await this.call<{ job_id: string }>('art_request', { action, ...data })
    return readJob<T>(offset => this.call('art_job', { job_id, offset }), this.signal)
  }

  async upload(bytes: Uint8Array, progress: (percent: number) => void) {
    const { upload_id } = await this.call<{ upload_id: string }>('art_upload_begin', { size: bytes.length })
    for (let offset = 0; offset < bytes.length; offset += 24 * 1024) {
      const chunk = bytes.subarray(offset, offset + 24 * 1024)
      const ack = await this.call<{ offset: number }>('art_upload_chunk', { upload_id, offset, bytes: encode(chunk) })
      if (ack.offset !== offset + chunk.length) throw new Error('Photo transfer was interrupted')
      progress(Math.round(ack.offset / bytes.length * 100))
    }
    const d = new Date()
    const pad = (n: number) => String(n).padStart(2, '0')
    return this.request<{ content_id?: string }>('upload', {
      upload_id, image_date: `${d.getFullYear()}:${pad(d.getMonth() + 1)}:${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`,
    })
  }
}

/** Re-encode locally: strip EXIF/GPS and bound the TV transfer without cropping the photo. */
export async function preparePhoto(file: File): Promise<Uint8Array> {
  if (!['image/jpeg', 'image/png', 'image/webp'].includes(file.type) || file.size > 25 * 1024 * 1024) throw new Error('Choose a JPEG, PNG or WebP photo under 25 MB.')
  checkImage(new Uint8Array(await file.arrayBuffer()),25*1024*1024)
  const bitmap = await createImageBitmap(file)
  try {
    const scale = Math.min(1, 3840 / Math.max(bitmap.width, bitmap.height), Math.sqrt(8_294_400 / (bitmap.width * bitmap.height)))
    const canvas = document.createElement('canvas')
    canvas.width = Math.max(1, Math.round(bitmap.width * scale))
    canvas.height = Math.max(1, Math.round(bitmap.height * scale))
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('This browser cannot prepare photos.')
    ctx.fillStyle = '#fff'
    ctx.fillRect(0, 0, canvas.width, canvas.height)
    ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height)
    for (const quality of [0.92, 0.82, 0.7, 0.55]) {
      const blob = await new Promise<Blob | null>(resolve => canvas.toBlob(resolve, 'image/jpeg', quality))
      if (blob && blob.size <= 2 * 1024 * 1024) return new Uint8Array(await blob.arrayBuffer())
    }
    throw new Error('This photo is too detailed to fit. Try a smaller image.')
  } finally { bitmap.close() }
}
