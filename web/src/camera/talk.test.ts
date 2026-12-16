import { afterEach, describe, expect, it, vi } from 'vitest'
import { TalkError, microphone, startTalk } from './talk'

afterEach(() => vi.unstubAllGlobals())

function mediaDevices(getUserMedia?: () => Promise<unknown>) {
  vi.stubGlobal('navigator', { mediaDevices: getUserMedia ? { getUserMedia } : undefined })
}

describe('the microphone', () => {
  it('needs a secure page', async () => {
    mediaDevices()
    vi.stubGlobal('isSecureContext', false)
    await expect(microphone()).rejects.toMatchObject({ problem: 'insecure' })
    vi.stubGlobal('isSecureContext', true)
    await expect(microphone()).rejects.toMatchObject({ problem: 'unsupported' })
  })
  it('says when permission is refused or there is none', async () => {
    mediaDevices(() => Promise.reject(Object.assign(new Error('no'), { name: 'NotAllowedError' })))
    await expect(microphone()).rejects.toMatchObject({ problem: 'denied' })
    mediaDevices(() => Promise.reject(Object.assign(new Error('none'), { name: 'NotFoundError' })))
    await expect(microphone()).rejects.toBeInstanceOf(TalkError)
    await expect(microphone()).rejects.toMatchObject({ problem: 'no_mic' })
  })
})

class FakePeer extends EventTarget {
  static made: FakePeer[] = []
  connectionState = 'new'
  iceGatheringState = 'complete'
  localDescription: { sdp: string } | null = null
  sent: { track: unknown; init: unknown }[] = []
  closed = false
  constructor() {
    super()
    FakePeer.made.push(this)
  }
  addTransceiver(track: unknown, init: unknown) {
    this.sent.push({ track, init })
    return { setCodecPreferences: vi.fn() }
  }
  async createOffer() {
    return { type: 'offer', sdp: 'talk-offer' }
  }
  async setLocalDescription(d: { sdp: string }) {
    this.localDescription = d
  }
  async setRemoteDescription() {
    this.connectionState = 'connected'
  }
  close() {
    this.closed = true
    this.connectionState = 'closed'
  }
}

describe('talking', () => {
  it('sends the microphone one way, and stopping frees it', async () => {
    const track = { kind: 'audio', stop: vi.fn() }
    const stream = { getTracks: () => [track], getAudioTracks: () => [track] }
    mediaDevices(() => Promise.resolve(stream))
    vi.stubGlobal('RTCPeerConnection', FakePeer)
    vi.stubGlobal('RTCRtpSender', { getCapabilities: () => ({ codecs: [{ mimeType: 'audio/opus' }, { mimeType: 'audio/PCMU' }] }) })
    const signal = vi.fn(async (offer: string) => `answer to ${offer}`)
    const stop = await startTalk(signal, { onEnd: () => {} })
    const peer = FakePeer.made[0]!
    expect(signal).toHaveBeenCalledWith('talk-offer')
    expect(peer.sent[0]!.init).toEqual({ direction: 'sendonly', streams: [stream] })
    stop()
    expect(peer.closed).toBe(true)
    expect(track.stop).toHaveBeenCalled()
  })
  it('frees the microphone when the server refuses', async () => {
    const track = { kind: 'audio', stop: vi.fn() }
    mediaDevices(() => Promise.resolve({ getTracks: () => [track], getAudioTracks: () => [track] }))
    vi.stubGlobal('RTCPeerConnection', FakePeer)
    await expect(startTalk(() => Promise.reject(new Error('camera.door has no speaker')), { onEnd: () => {} })).rejects.toThrow('no speaker')
    expect(track.stop).toHaveBeenCalled()
  })
})
