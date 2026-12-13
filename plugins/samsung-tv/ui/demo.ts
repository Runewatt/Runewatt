const publicUrl = (path: string) => `${import.meta.env.BASE_URL}${path}`
import { encode, type Artwork } from '../../../web/src/plugin-ui/gallery-client'
import manifest from '../pkg/runewatt-plugin.json'
export const definition = {
  manifest,
  seeds:[{ entity_id:'media_player.living_room_frame',state:'on',area:'living_room',attributes:{friendly_name:'Living room Frame',device_class:'tv',frame_art:true,supported_features:0,tv_name:'Living room Frame',connection:'paired',paired:true,art_supported:true,tvs:[{entity_id:'media_player.living_room_frame',name:'Living room Frame',connection:'paired',art_supported:true,frame_art:true}]}}],
  create: () => new FrameMock(),
}

/** Browser-only demo of the same job/chunk protocol. Never connects to a TV. */
export class FrameMock {
  private photos: Artwork[] = [
    { content_id: 'MY_F001', category_id: 'MY-C0002', image_date: '2026:12:01 09:00:00' },
    { content_id: 'MY_F002', category_id: 'MY-C0002', image_date: '2026:12:02 14:30:00' },
    { content_id: 'MY_F003', category_id: 'MY-C0002', image_date: '2026:12:03 11:00:00' },
  ]
  private images = new Map<string, string>()
  private result = new Uint8Array()
  private upload = ''
  private job = 0
  private current = 'MY_F001'
  private on = true
  async call(service: string, data: Record<string, unknown>) {
    if (service === 'pair') return { status: 'Demo TV is already paired' }
    if (service === 'art_upload_begin') { this.upload = ''; return { upload_id: 'demo-upload' } }
    if (service === 'art_upload_chunk') { this.upload += atob(String(data.bytes)); return { offset: this.upload.length } }
    if (service === 'art_job') {
      const offset = Number(data.offset ?? 0)
      const next = Math.min(offset + 24 * 1024, this.result.length)
      return { status: 'done', bytes: encode(this.result.slice(offset, next)), next, total: this.result.length }
    }
    if (service !== 'art_request') throw new Error('Unsupported demo Frame action')
    let result: unknown = {}
    switch (data.action) {
      case 'list': result = { items: this.photos }; break
      case 'status': result = { value: this.on ? 'on' : 'off' }; break
      case 'current': result = { content_id: this.current }; break
      case 'mode': this.on = !!data.on; break
      case 'show': this.current = String(data.content_id); break
      case 'slideshow': break
      case 'upload': {
        const content_id = `MY_F${String(this.photos.length + 1).padStart(3, '0')}`
        this.photos.push({ content_id, category_id: 'MY-C0002', image_date: String(data.image_date) })
        this.images.set(content_id, btoa(this.upload))
        this.upload = ''
        result = { content_id }
        break
      }
      case 'thumbnail': {
        const id = String(data.content_id)
        if (!this.images.has(id)) {
          const file = ['album-porch-light.jpg', 'album-indoor-weather.jpg', 'album-small-hours.jpg'][this.photos.findIndex(p => p.content_id === id)]
          if (!file) throw new Error('Photo not found')
          const response = await fetch(publicUrl(`demo/${file}`))
          if (!response.ok) throw new Error('Demo preview unavailable')
          this.images.set(id, encode(new Uint8Array(await response.arrayBuffer())))
        }
        result = { mime: 'image/jpeg', bytes: this.images.get(id) }
        break
      }
      default: throw new Error('Unsupported demo Frame action')
    }
    this.result = new TextEncoder().encode(JSON.stringify(result))
    return { job_id: `demo-${++this.job}` }
  }
}
