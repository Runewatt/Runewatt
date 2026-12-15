import { afterEach, describe, expect, it, vi } from 'vitest'
import { parseFrame, playWebRtc, playWebSocket, safePicture, serverUrl, toMicros } from './stream'

function frame(key: boolean, ts: number, body: number[]) {
  const b = new ArrayBuffer(9 + body.length)
  const v = new DataView(b)
  v.setUint8(0, key ? 1 : 0)
  v.setBigUint64(1, BigInt(ts))
  new Uint8Array(b, 9).set(body)
  return b
}

describe('the WebSocket stream format', () => {
  it('reads flags, the 90 kHz timestamp and the Annex B payload', () => {
    const f = parseFrame(frame(true, 2 ** 40 + 9000, [0, 0, 0, 1, 0x65]))!
    expect(f.key).toBe(true)
    expect(f.ts).toBe(2 ** 40 + 9000)
    expect([...f.data]).toEqual([0, 0, 0, 1, 0x65])
    expect(parseFrame(frame(false, 1, [9]))!.key).toBe(false)
    expect(parseFrame(new ArrayBuffer(5))).toBeNull()
  })
  it('converts timestamps to microseconds', () => {
    expect(toMicros(90_000)).toBe(1_000_000)
    expect(toMicros(9000)).toBe(100_000)
  })
})

describe('addresses', () => {
  it('builds server URLs and WebSocket URLs, only from server paths', () => {
    expect(serverUrl('https://home.example:8443', '/api/runewatt/camera/camera.a/stream?token=x', true)).toBe(
      'wss://home.example:8443/api/runewatt/camera/camera.a/stream?token=x',
    )
    expect(serverUrl('http://10.0.0.2:8123', '/api/camera_proxy/camera.a?token=x')).toBe('http://10.0.0.2:8123/api/camera_proxy/camera.a?token=x')
    expect(() => serverUrl('http://h', '//evil.example/x')).toThrow()
    expect(() => serverUrl('http://h', 'https://evil.example/x')).toThrow()
  })
  it('shows only safe pictures', () => {
    expect(safePicture('/api/camera_proxy/camera.a?token=abc')).toBe('/api/camera_proxy/camera.a?token=abc')
    expect(safePicture('/api/camera_proxy/camera.a?token=abc', 'http://ha.local:8123')).toBe('http://ha.local:8123/api/camera_proxy/camera.a?token=abc')
    expect(safePicture('data:image/jpeg;base64,AAAA')).toBe('data:image/jpeg;base64,AAAA')
    for (const bad of ['https://evil.example/a.jpg', '//evil.example/a.jpg', 'data:image/svg+xml;base64,AAAA', 'javascript:alert(1)', 42, null])
      expect(safePicture(bad)).toBeNull()
  })
})

// Fakes for the browser APIs jsdom doesn't have.
class FakeSocket {
  static last: FakeSocket
  binaryType = ''
  onmessage: ((e: { data: unknown }) => void) | null = null
  onclose: ((e: { reason: string }) => void) | null = null
  onerror: (() => void) | null = null
  closed = false
  constructor(public url: string) {
    FakeSocket.last = this
  }
  close() {
    this.closed = true
  }
  /** The server sends `data`. */
  serve(data: unknown) {
    this.onmessage?.({ data })
  }
}

class FakeDecoder {
  static made: FakeDecoder[] = []
  state = 'unconfigured'
  decodeQueueSize = 0
  config: unknown
  chunks: { type: string; timestamp: number }[] = []
  constructor(private init: { output: (f: unknown) => void; error: (e: unknown) => void }) {
    FakeDecoder.made.push(this)
  }
  static isConfigSupported(c: { codec: string }) {
    return Promise.resolve({ supported: c.codec.startsWith('avc1') })
  }
  configure(c: unknown) {
    this.config = c
    this.state = 'configured'
  }
  decode(chunk: { type: string; timestamp: number }) {
    this.chunks.push(chunk)
    this.init.output({ displayWidth: 160, displayHeight: 120, close() {} })
  }
  close() {
    this.state = 'closed'
  }
}

class FakeChunk {
  type: string
  timestamp: number
  constructor(o: { type: string; timestamp: number }) {
    this.type = o.type
    this.timestamp = o.timestamp
  }
}

const settle = () => new Promise((r) => setTimeout(r, 0))

describe('playing the WebSocket stream', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    FakeDecoder.made = []
  })
  function stub() {
    vi.stubGlobal('WebSocket', FakeSocket)
    vi.stubGlobal('VideoDecoder', FakeDecoder)
    vi.stubGlobal('EncodedVideoChunk', FakeChunk)
    return { width: 0, height: 0, getContext: () => ({ drawImage() {} }) } as unknown as HTMLCanvasElement
  }

  it('waits for a key frame, decodes Annex B without a description and passes status along', async () => {
    const canvas = stub()
    const statuses: unknown[] = []
    const started = playWebSocket(canvas, 'ws://h/stream', { onStatus: (s) => statuses.push(s), onEnd: () => {} })
    const ws = FakeSocket.last
    expect(ws.binaryType).toBe('arraybuffer')
    ws.serve(JSON.stringify({ type: 'status', state: 'retrying', message: '401 Unauthorized' }))
    ws.serve(JSON.stringify({ type: 'params', codec: 'avc1.42c01e', width: 160, height: 120 }))
    ws.serve(frame(false, 9000, [1])) // a delta before any key frame: dropped
    ws.serve(frame(true, 18000, [0, 0, 0, 1, 0x65]))
    ws.serve(frame(false, 27000, [2]))
    const stop = await started
    await settle()
    const d = FakeDecoder.made[0]!
    expect(d.config).toEqual({ codec: 'avc1.42c01e', optimizeForLatency: true })
    expect(d.chunks.map((c) => [c.type, c.timestamp])).toEqual([
      ['key', 200_000],
      ['delta', 300_000],
    ])
    expect(canvas.width).toBe(160)
    expect(statuses).toEqual([{ state: 'retrying', message: '401 Unauthorized' }, { state: 'live' }])
    stop()
    expect(ws.closed).toBe(true)
    expect(d.state).toBe('closed')
  })

  it("fails before the first picture when the browser can't decode the codec, or the socket closes", async () => {
    const canvas = stub()
    const a = playWebSocket(canvas, 'ws://h/stream', { onStatus: () => {}, onEnd: () => {} })
    FakeSocket.last.serve(JSON.stringify({ type: 'params', codec: 'hvc1.1.6.L93.B0', width: 1920, height: 1080 }))
    await expect(a).rejects.toThrow("can't decode hvc1")
    const b = playWebSocket(canvas, 'ws://h/stream', { onStatus: () => {}, onEnd: () => {} })
    FakeSocket.last.onclose?.({ reason: 'the camera was removed' })
    await expect(b).rejects.toThrow('the camera was removed')
  })

  it('reports a drop after playing started', async () => {
    const canvas = stub()
    const ended: string[] = []
    const p = playWebSocket(canvas, 'ws://h/stream', { onStatus: () => {}, onEnd: (w) => ended.push(w) })
    const ws = FakeSocket.last
    ws.serve(JSON.stringify({ type: 'params', codec: 'avc1.42c01e', width: 160, height: 120 }))
    ws.serve(frame(true, 0, [0, 0, 0, 1, 0x65]))
    await p
    ws.onclose?.({ reason: '' })
    expect(ended).toEqual(['The camera stream closed'])
  })

  it('without WebCodecs it refuses at once (the player falls back to snapshots)', async () => {
    vi.stubGlobal('VideoDecoder', undefined)
    await expect(playWebSocket({} as HTMLCanvasElement, 'ws://h', { onStatus: () => {}, onEnd: () => {} })).rejects.toThrow('WebCodecs')
  })
})

/** A peer connection that connects at once and never sends a track. */
class FakePeer extends EventTarget {
  static made: FakePeer[] = []
  connectionState = 'new'
  iceGatheringState = 'complete'
  localDescription: { sdp: string } | null = null
  ontrack: ((e: unknown) => void) | null = null
  closed = false
  constructor() {
    super()
    FakePeer.made.push(this)
  }
  addTransceiver() {}
  async createOffer() {
    return { type: 'offer', sdp: 'offer' }
  }
  async setLocalDescription(d: { sdp: string }) {
    this.localDescription = d
  }
  async setRemoteDescription() {
    this.connectionState = 'connected'
  }
  close() {
    this.closed = true
  }
}

describe('playing over WebRTC', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    FakePeer.made = []
  })
  it('counts only a picture as playing: connected with nothing to show falls back', async () => {
    vi.stubGlobal('RTCPeerConnection', FakePeer)
    const video = document.createElement('video')
    const played = playWebRtc(video, async () => 'answer', { pictureMs: 50, onEnd: () => {} })
    await expect(played).rejects.toThrow('no picture')
    expect(FakePeer.made[0]!.closed).toBe(true)
  })
  it('resolves on the first picture', async () => {
    vi.stubGlobal('RTCPeerConnection', FakePeer)
    const video = document.createElement('video')
    const played = playWebRtc(video, async () => 'answer', { pictureMs: 5000, onEnd: () => {} })
    await settle()
    await settle()
    video.dispatchEvent(new Event('loadeddata'))
    const stop = await played
    expect(FakePeer.made[0]!.closed).toBe(false)
    stop()
    expect(FakePeer.made[0]!.closed).toBe(true)
  })
})
