// Camera playback for Runewatt cameras (docs/cameras.md). Three ways in, best first:
//
//   1. WebRTC: the server answers our offer (it's ICE-lite) and sends the camera's own H.264 or
//      H.265 straight through, with no re-encoding. It needs UDP to reach the server.
//   2. The WebSocket stream: the same video as binary frames, decoded here with WebCodecs and
//      drawn on a canvas. It works through anything that passes WebSockets (a reverse proxy, a
//      tunnel for remote access).
//   3. Snapshots: a still picture refreshed every couple of seconds.
//
// Against plain Home Assistant (no `runewatt/camera/stream` command) the entity_picture is used.
//
// The camera's sound comes along on the first two (muted until the person unmutes): a second
// WebRTC track in the same stream, or audio messages on the WebSocket (./sound.ts).

import type { AudioParams, StreamSound } from './sound'

export interface StreamParams {
  codec: string
  width: number
  height: number
}

export interface CameraStatus {
  state: 'idle' | 'connecting' | 'live' | 'retrying' | 'waiting'
  message?: string
}

/** `runewatt/camera/stream` answers with this. Paths carry a short-lived signed token. */
export interface CameraSession {
  entity_id: string
  token: string
  /** Unix seconds. */
  expires_at: number
  stream_path: string
  snapshot_path: string
  webrtc: boolean
  snapshot_only?: boolean
  /** The server brings the camera's sound along (when the camera has any). */
  audio?: boolean
  /** This camera has a speaker and this token may talk through it (`runewatt/camera/talk`). */
  talk?: boolean
  status: CameraStatus
  params: StreamParams | null
}

export type Stop = () => void

/**
 * One binary message of the WebSocket stream: [flags][u64 BE timestamp, 90 kHz][data]. Flags
 * bit 0: a key frame; bit 1: sound (the data is an audio frame, not Annex B video).
 */
export function parseFrame(buf: ArrayBuffer): { key: boolean; audio: boolean; ts: number; data: Uint8Array } | null {
  if (buf.byteLength < 10) return null
  const v = new DataView(buf)
  const flags = v.getUint8(0)
  return { key: (flags & 1) === 1, audio: (flags & 2) === 2, ts: Number(v.getBigUint64(1)), data: new Uint8Array(buf, 9) }
}

/** 90 kHz ticks to microseconds (WebCodecs timestamps). */
export const toMicros = (ts: number) => Math.round((ts * 100) / 9)

/** A server path (starting with one `/`) as an absolute URL on `base`; `ws` for WebSocket. */
export function serverUrl(base: string, path: string, ws = false): string {
  if (!/^\/(?!\/)/.test(path)) throw new Error('not a server path')
  const u = new URL(path, base)
  if (ws) u.protocol = u.protocol === 'https:' ? 'wss:' : 'ws:'
  return u.toString()
}

/** The entity_picture to show, if it's safe: a same-server path, blob: or a raster data: URL. */
export function safePicture(p: unknown, base?: string): string | null {
  if (typeof p !== 'string') return null
  if (/^\/(?!\/)[A-Za-z0-9/_.?=&%-]*$/.test(p)) return base ? serverUrl(base, p) : p
  if (/^blob:/.test(p) || /^data:image\/(png|jpeg|webp);/.test(p)) return p
  return null
}

/** True when this browser can play the stream with WebCodecs. */
export async function canDecode(codec: string): Promise<boolean> {
  if (typeof VideoDecoder === 'undefined') return false
  try {
    return !!(await VideoDecoder.isConfigSupported({ codec, optimizeForLatency: true })).supported
  } catch {
    return false
  }
}

function wait(ms: number) {
  return new Promise<void>((r) => setTimeout(r, ms))
}

/**
 * Play over WebRTC. Resolves once the connection is up (video follows when the camera sends
 * it); rejects if it can't connect within `timeoutMs`. `onEnd` runs if it drops later.
 */
export async function playWebRtc(
  video: HTMLVideoElement,
  signal: (offer: string) => Promise<string>,
  opts: {
    timeoutMs?: number
    pictureMs?: number
    onEnd: (why: string) => void
    /** Ask for the camera's sound too; `onAudio` runs when it starts coming. */
    audio?: boolean
    onAudio?: () => void
  },
): Promise<Stop> {
  if (typeof RTCPeerConnection === 'undefined') throw new Error('this browser has no WebRTC')
  const pc = new RTCPeerConnection({ iceServers: [] })
  let stopped = false
  const stop = () => {
    stopped = true
    pc.close()
    video.srcObject = null
  }
  try {
    pc.addTransceiver('video', { direction: 'recvonly' })
    if (opts.audio) pc.addTransceiver('audio', { direction: 'recvonly' })
    // Picture and sound in one stream, so the video element keeps them in step.
    let media: MediaStream | null = null
    pc.ontrack = (e) => {
      media ??= new MediaStream()
      media.addTrack(e.track)
      if (video.srcObject !== media) video.srcObject = media
      video.play().catch(() => {})
      // A remote track is muted until packets come: unmuted means the camera has sound.
      if (e.track.kind === 'audio') {
        if (!e.track.muted) opts.onAudio?.()
        else e.track.addEventListener('unmute', () => opts.onAudio?.(), { once: true })
      }
    }
    await pc.setLocalDescription(await pc.createOffer())
    // The server is ICE-lite: it learns our address from our checks, so candidates in the
    // offer are optional. Give gathering a moment anyway; it helps some networks.
    const gathered = new Promise<void>((r) => {
      if (pc.iceGatheringState === 'complete') r()
      pc.addEventListener('icegatheringstatechange', () => pc.iceGatheringState === 'complete' && r())
    })
    await Promise.race([gathered, wait(1000)])
    const answer = await signal(pc.localDescription!.sdp)
    await pc.setRemoteDescription({ type: 'answer', sdp: answer })
    await new Promise<void>((resolve, reject) => {
      const t = setTimeout(() => reject(new Error("WebRTC couldn't connect (UDP may be blocked)")), opts.timeoutMs ?? 8000)
      const check = () => {
        if (pc.connectionState === 'connected') {
          clearTimeout(t)
          resolve()
        } else if (pc.connectionState === 'failed' || pc.connectionState === 'closed') {
          clearTimeout(t)
          reject(new Error("WebRTC couldn't connect"))
        }
      }
      pc.addEventListener('connectionstatechange', check)
      check()
    })
    // Connected isn't playing: a codec the browser won't decode, or media that never
    // makes it through, leaves a black video. Wait for the first picture so the caller
    // can fall back to the WebSocket stream instead.
    await firstPicture(video, opts.pictureMs ?? 10_000)
  } catch (e) {
    stop()
    throw e
  }
  pc.addEventListener('connectionstatechange', () => {
    if (!stopped && (pc.connectionState === 'failed' || pc.connectionState === 'disconnected')) {
      stop()
      opts.onEnd('The WebRTC connection dropped')
    }
  })
  return stop
}

/** Resolves once the video has a picture to show; rejects after `ms` without one. */
function firstPicture(video: HTMLVideoElement, ms: number): Promise<void> {
  return new Promise((resolve, reject) => {
    if (video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) return resolve()
    const done = () => {
      clearTimeout(t)
      resolve()
    }
    const t = setTimeout(() => {
      video.removeEventListener('loadeddata', done)
      reject(new Error('WebRTC connected but no picture came'))
    }, ms)
    video.addEventListener('loadeddata', done, { once: true })
  })
}

/**
 * Play the WebSocket stream on a canvas. Resolves when the first picture is drawn; rejects if
 * the socket closes first or the browser can't decode the codec. Status messages (connecting,
 * retrying with the reason) go to `onStatus` meanwhile. `onEnd` runs if it drops later.
 */
export function playWebSocket(
  canvas: HTMLCanvasElement,
  url: string,
  opts: { onStatus: (s: CameraStatus) => void; onEnd: (why: string) => void; sound?: StreamSound },
): Promise<Stop> {
  return new Promise((resolve, reject) => {
    if (typeof VideoDecoder === 'undefined') return reject(new Error('this browser has no WebCodecs'))
    const ws = new WebSocket(url)
    ws.binaryType = 'arraybuffer'
    let decoder: VideoDecoder | null = null
    let codec = ''
    let last: StreamParams | null = null
    let started = false
    let stopped = false
    let needKey = true
    const ctx = canvas.getContext('2d')
    const stop = () => {
      if (stopped) return
      stopped = true
      ws.close()
      if (decoder && decoder.state !== 'closed') decoder.close()
      opts.sound?.close()
    }
    const fail = (why: string) => {
      const was = started
      stop()
      if (was) opts.onEnd(why)
      else reject(new Error(why))
    }
    const configure = async (p: StreamParams) => {
      last = p
      if (p.codec === codec && decoder && decoder.state !== 'closed') return
      if (!(await canDecode(p.codec))) return fail(`this browser can't decode ${p.codec}`)
      if (decoder && decoder.state !== 'closed') decoder.close()
      codec = p.codec
      needKey = true
      decoder = new VideoDecoder({
        output: (frame) => {
          if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
            canvas.width = frame.displayWidth
            canvas.height = frame.displayHeight
          }
          ctx?.drawImage(frame, 0, 0)
          frame.close()
          if (!started && !stopped) {
            started = true
            opts.onStatus({ state: 'live' })
            resolve(stop)
          }
        },
        // A broken frame: wait for the next key frame rather than giving up.
        error: () => {
          needKey = true
          codec = ''
        },
      })
      decoder.configure({ codec: p.codec, optimizeForLatency: true })
    }
    let pending: Promise<void> = Promise.resolve()
    ws.onmessage = (ev) => {
      if (typeof ev.data === 'string') {
        let m: { type?: string } & Partial<StreamParams> & Partial<CameraStatus> & Partial<AudioParams>
        try {
          m = JSON.parse(ev.data)
        } catch {
          return
        }
        if (m.type === 'params' && typeof m.codec === 'string') pending = pending.then(() => configure(m as StreamParams))
        else if (m.type === 'status' && m.state) opts.onStatus({ state: m.state, message: m.message })
        else if (m.type === 'audio' && typeof m.codec === 'string' && typeof m.sample_rate === 'number')
          opts.sound?.configure({ codec: m.codec, sample_rate: m.sample_rate, channels: m.channels ?? 1, description: m.description })
        return
      }
      const f = parseFrame(ev.data as ArrayBuffer)
      if (!f) return
      if (f.audio) {
        if (!stopped) opts.sound?.frame(f.ts, f.data)
        return
      }
      pending = pending.then(async () => {
        if (stopped || !last) return // waiting for params
        if (!decoder || decoder.state === 'closed') {
          if (!f.key) return
          await configure(last) // after a decoding error, start again at a key frame
        }
        if (!decoder || decoder.state !== 'configured') return
        if (needKey && !f.key) return
        // Falling behind: drop until the next key frame instead of building a delay.
        if (!f.key && decoder.decodeQueueSize > 8) {
          needKey = true
          return
        }
        needKey = false
        decoder.decode(new EncodedVideoChunk({ type: f.key ? 'key' : 'delta', timestamp: toMicros(f.ts), data: f.data }))
      })
    }
    ws.onclose = (ev) => {
      if (!stopped) fail(ev.reason || 'The camera stream closed')
    }
    ws.onerror = () => {
      if (!stopped) fail("Couldn't open the camera stream")
    }
  })
}
