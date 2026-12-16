// Push to talk: the microphone to a camera's speaker (docs/cameras.md). The browser opens a
// WebRTC session that sends one audio track; the server takes it as G.711 (PCMU or PCMA,
// whichever the camera's speaker wants) and hands it on. Every browser offers G.711, so
// nothing is transcoded on the way.

export type Stop = () => void

/** Why talking couldn't start, for a message to show. */
export type TalkProblem = 'insecure' | 'unsupported' | 'denied' | 'no_mic' | 'failed'

export class TalkError extends Error {
  constructor(
    public problem: TalkProblem,
    message?: string,
  ) {
    super(message ?? problem)
  }
}

/** The microphone, or why not. Browsers only offer it on https:// (or localhost). */
export async function microphone(): Promise<MediaStream> {
  const md = typeof navigator !== 'undefined' ? navigator.mediaDevices : undefined
  if (!md?.getUserMedia) {
    throw new TalkError(typeof isSecureContext !== 'undefined' && !isSecureContext ? 'insecure' : 'unsupported')
  }
  try {
    return await md.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true } })
  } catch (e) {
    const name = (e as { name?: string }).name
    if (name === 'NotAllowedError' || name === 'SecurityError') throw new TalkError('denied')
    if (name === 'NotFoundError' || name === 'OverconstrainedError') throw new TalkError('no_mic')
    throw new TalkError('failed', e instanceof Error ? e.message : undefined)
  }
}

/** G.711 first, so the offer leads with what cameras' speakers take. */
function preferG711(t: RTCRtpTransceiver) {
  const caps = typeof RTCRtpSender !== 'undefined' && RTCRtpSender.getCapabilities?.('audio')
  if (!caps || !t.setCodecPreferences) return
  const g711 = caps.codecs.filter((c) => /^audio\/(PCMU|PCMA)$/i.test(c.mimeType))
  if (!g711.length) return
  try {
    t.setCodecPreferences([...g711, ...caps.codecs.filter((c) => !g711.includes(c))])
  } catch {
    /* the browser's own order then */
  }
}

/**
 * Start talking. Resolves once connected; the returned function stops (and frees the
 * microphone). `onEnd` runs if the session ends by itself (it dropped, or ran out of time).
 */
export async function startTalk(
  signal: (offer: string) => Promise<string>,
  opts: { timeoutMs?: number; onEnd: (why: string) => void },
): Promise<Stop> {
  if (typeof RTCPeerConnection === 'undefined') throw new TalkError('unsupported')
  const mic = await microphone()
  const pc = new RTCPeerConnection({ iceServers: [] })
  let stopped = false
  const stop = () => {
    if (stopped) return
    stopped = true
    pc.close()
    mic.getTracks().forEach((t) => t.stop())
  }
  try {
    const track = mic.getAudioTracks()[0]
    if (!track) throw new TalkError('no_mic')
    preferG711(pc.addTransceiver(track, { direction: 'sendonly', streams: [mic] }))
    await pc.setLocalDescription(await pc.createOffer())
    const gathered = new Promise<void>((r) => {
      if (pc.iceGatheringState === 'complete') r()
      pc.addEventListener('icegatheringstatechange', () => pc.iceGatheringState === 'complete' && r())
    })
    await Promise.race([gathered, new Promise((r) => setTimeout(r, 1000))])
    const answer = await signal(pc.localDescription!.sdp)
    await pc.setRemoteDescription({ type: 'answer', sdp: answer })
    await new Promise<void>((resolve, reject) => {
      const t = setTimeout(() => reject(new TalkError('failed', "WebRTC couldn't connect (UDP may be blocked)")), opts.timeoutMs ?? 8000)
      const check = () => {
        if (pc.connectionState === 'connected') {
          clearTimeout(t)
          resolve()
        } else if (pc.connectionState === 'failed' || pc.connectionState === 'closed') {
          clearTimeout(t)
          reject(new TalkError('failed', "WebRTC couldn't connect"))
        }
      }
      pc.addEventListener('connectionstatechange', check)
      check()
    })
  } catch (e) {
    stop()
    throw e
  }
  pc.addEventListener('connectionstatechange', () => {
    if (!stopped && ['failed', 'disconnected', 'closed'].includes(pc.connectionState)) {
      stop()
      opts.onEnd('The talk connection dropped')
    }
  })
  return stop
}
