<script setup lang="ts">
// Plays a camera: live (WebRTC, then the WebSocket stream, then fast snapshots) or as a
// snapshot that refreshes (`live: false`, the dashboard default, like HA's camera_view: auto).
// See src/camera/stream.ts and docs/cameras.md. Live video brings the camera's sound, muted
// until the sound button is pressed; cameras with a speaker get a hold-to-talk button.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import Icon from './Icon.vue'
import NewPip from './NewPip.vue'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { playWebRtc, playWebSocket, safePicture, serverUrl, type CameraSession, type CameraStatus, type Stop } from '@/camera/stream'
import { StreamSound } from '@/camera/sound'
import { startTalk, TalkError } from '@/camera/talk'

const props = withDefaults(defineProps<{ entityId: string; live?: boolean; fit?: 'cover' | 'contain' }>(), { live: false, fit: 'contain' })

const hass = useHass()
const video = ref<HTMLVideoElement | null>(null)
const canvas = ref<HTMLCanvasElement | null>(null)
/** How the picture is arriving now. `picture` is the entity_picture (plain Home Assistant). */
const how = ref<'webrtc' | 'stream' | 'snapshot' | 'picture' | null>(null)
const status = ref<CameraStatus>({ state: 'connecting' })
const problem = ref<string | null>(null)
const snapshot = ref<string | null>(null)
const hasVideo = ref(false)
/** The camera has no snapshot address; only live video works. */
const noSnapshots = ref(false)
/** The camera's sound is coming, and whether it's on (always off to begin with). */
const soundAvailable = ref(false)
const soundOn = ref(false)
/** The camera has a speaker and this token may talk through it. */
const canTalk = ref(false)
const talking = ref<'off' | 'starting' | 'on'>('off')
const talkProblem = ref<string | null>(null)

let session: CameraSession | null = null
let stopPlayback: Stop | null = null
let timer: ReturnType<typeof setTimeout> | null = null
let generation = 0
let webrtcFailed = false
let sound: StreamSound | null = null
let stopTalk: Stop | null = null
/** The talk button is held (or its key is down). */
let wantTalk = false
let talkProblemTimer: ReturnType<typeof setTimeout> | null = null

const entity = computed(() => hass.entities[props.entityId])
const base = () => hass.httpSession()?.baseUrl ?? location.origin
const picture = computed(() => safePicture(entity.value?.attributes.entity_picture, hass.httpSession()?.baseUrl))

function clearTimer() {
  if (timer) clearTimeout(timer)
  timer = null
}

function stopAll() {
  generation++
  clearTimer()
  stopPlayback?.()
  stopPlayback = null
  sound = null
  soundAvailable.value = false
  hasVideo.value = false
  endTalk()
  if (snapshot.value?.startsWith('blob:')) URL.revokeObjectURL(snapshot.value)
  snapshot.value = null
}

async function fetchSession(): Promise<CameraSession> {
  const c = hass.conn
  if (!c || hass.offline) throw new Error(hass.offline ? t('cp.back') : t('hb.not_connected'))
  return c.sendMessagePromise<CameraSession>({ type: 'runewatt/camera/stream', entity_id: props.entityId })
}

/** A fresh session when the token is about to run out (snapshots reuse it). */
async function currentSession(): Promise<CameraSession> {
  if (!session || session.expires_at - Date.now() / 1000 < 60) session = await fetchSession()
  return session
}

async function start() {
  stopAll()
  const my = generation
  problem.value = null
  status.value = { state: 'connecting' }
  if (!entity.value || entity.value.state === 'unavailable') {
    how.value = null
    problem.value = t('cp.unavailable')
    return
  }
  try {
    session = await fetchSession()
  } catch (e) {
    if (my !== generation) return
    const code = (e as { code?: string }).code
    // Plain Home Assistant (or the demo): no Runewatt camera commands; show the entity_picture.
    if (code === 'unknown_command') {
      how.value = 'picture'
      return
    }
    how.value = null
    problem.value = e instanceof Error ? e.message : t('cp.unavailable')
    return
  }
  if (my !== generation) return
  status.value = session.status
  canTalk.value = !!session.talk && !!props.live
  if (!props.live || session.snapshot_only) return startSnapshots(my, props.live ? 2000 : 10_000)

  if (session.webrtc && !webrtcFailed && typeof RTCPeerConnection !== 'undefined' && video.value) {
    try {
      const c = hass.conn!
      const stop = await playWebRtc(
        video.value,
        (offer) => c.sendMessagePromise<{ answer: string }>({ type: 'runewatt/camera/webrtc', entity_id: props.entityId, offer }).then((r) => r.answer),
        {
          onEnd: () => my === generation && retry(2000),
          audio: !!session.audio,
          onAudio: () => my === generation && (soundAvailable.value = true),
        },
      )
      if (my !== generation) return stop()
      stopPlayback = stop
      how.value = 'webrtc'
      pollStatus(my)
      return
    } catch {
      if (my !== generation) return
      webrtcFailed = true // remembered while this player is open; the stream works more often
    }
  }
  if (canvas.value) {
    how.value = 'stream'
    const streamSound = session.audio ? new StreamSound(() => my === generation && (soundAvailable.value = true)) : undefined
    streamSound?.setMuted(!soundOn.value)
    sound = streamSound ?? null
    const path = session.audio ? `${session.stream_path}&audio=1` : session.stream_path
    try {
      const stop = await playWebSocket(canvas.value, serverUrl(base(), path, true), {
        onStatus: (s) => my === generation && (status.value = s),
        onEnd: () => my === generation && retry(2000),
        sound: streamSound,
      })
      if (my !== generation) return stop()
      stopPlayback = stop
      hasVideo.value = true
      return
    } catch (e) {
      if (my !== generation) return
      problem.value = null
      console.info('camera stream unavailable, using snapshots:', e)
    }
  }
  startSnapshots(my, 2000)
}

/** Sound on or off; on comes from a click, which is when browsers let sound start. */
function toggleSound() {
  soundOn.value = !soundOn.value
  if (video.value) {
    video.value.muted = !soundOn.value
    if (soundOn.value) video.value.play().catch(() => {})
  }
  sound?.setMuted(!soundOn.value)
}

function showTalkProblem(e: unknown) {
  const p = e instanceof TalkError ? e.problem : 'failed'
  const why = e instanceof Error && e.message !== p ? e.message : ''
  talkProblem.value =
    p === 'insecure' ? t('cp.talk_insecure')
    : p === 'denied' ? t('cp.talk_denied')
    : p === 'no_mic' ? t('cp.talk_no_mic')
    : p === 'unsupported' ? t('cp.talk_unsupported')
    : why ? t('cp.talk_failed_why', { why }) : t('cp.talk_failed')
  if (talkProblemTimer) clearTimeout(talkProblemTimer)
  talkProblemTimer = setTimeout(() => (talkProblem.value = null), 6000)
}

/** The talk button went down: start talking, for as long as it's held. */
async function talkDown() {
  wantTalk = true
  if (talking.value !== 'off' || !hass.conn) return
  const my = generation
  talking.value = 'starting'
  talkProblem.value = null
  const c = hass.conn
  try {
    const stop = await startTalk(
      (offer) => c.sendMessagePromise<{ answer: string }>({ type: 'runewatt/camera/talk', entity_id: props.entityId, offer }).then((r) => r.answer),
      {
        onEnd: () => {
          if (stopTalk !== stop) return
          stopTalk = null
          talking.value = 'off'
        },
      },
    )
    // Let go while it was starting (or the camera changed): stop straight away.
    if (!wantTalk || my !== generation) {
      stop()
      talking.value = 'off'
      return
    }
    stopTalk = stop
    talking.value = 'on'
  } catch (e) {
    talking.value = 'off'
    if (my === generation) showTalkProblem(e)
  }
}

/** Held by pointer: keep the pointer, so a finger that slides a little doesn't end it. */
function talkPointerDown(e: PointerEvent) {
  try {
    ;(e.currentTarget as HTMLElement | null)?.setPointerCapture?.(e.pointerId)
  } catch {
    /* not every pointer can be captured */
  }
  void talkDown()
}

/** The talk button came up. */
function talkUp() {
  wantTalk = false
  if (stopTalk) endTalk()
}

function endTalk() {
  wantTalk = false
  stopTalk?.()
  stopTalk = null
  if (talking.value === 'on') talking.value = 'off'
}

function talkKey(e: KeyboardEvent, down: boolean) {
  if (e.key !== ' ' && e.key !== 'Enter') return
  e.preventDefault()
  if (down && !e.repeat) void talkDown()
  else if (!down) talkUp()
}

function retry(ms: number) {
  clearTimer()
  stopPlayback?.()
  stopPlayback = null
  timer = setTimeout(start, ms)
}

/** While WebRTC is connected but no video has come yet, show what the camera is doing. */
function pollStatus(my: number) {
  timer = setTimeout(async () => {
    if (my !== generation || hasVideo.value) return
    try {
      status.value = (await fetchSession()).status
    } catch {
      /* keep the last status */
    }
    pollStatus(my)
  }, 2500)
}

function startSnapshots(my: number, every: number) {
  how.value = 'snapshot'
  const tick = async () => {
    if (my !== generation) return
    try {
      const s = await currentSession()
      const res = await fetch(serverUrl(base(), s.snapshot_path), { cache: 'no-store' })
      if (my !== generation) return
      if (res.status === 401 || res.status === 403) {
        if (my !== generation) return
        if (snapshot.value?.startsWith('blob:')) URL.revokeObjectURL(snapshot.value)
        snapshot.value = null
        problem.value = t('cp.access_denied')
        return
      }
      if (res.status === 404) {
        noSnapshots.value = true
        if (props.live) problem.value = t('cp.no_browser')
        return
      }
      if (!res.ok) throw new Error((await res.text()).slice(0, 200) || `HTTP ${res.status}`)
      const url = URL.createObjectURL(await res.blob())
      if (my !== generation) return URL.revokeObjectURL(url)
      if (snapshot.value?.startsWith('blob:')) URL.revokeObjectURL(snapshot.value)
      snapshot.value = url
      problem.value = null
      status.value = { state: 'live' }
    } catch (e) {
      if (my !== generation) return
      problem.value = e instanceof Error ? e.message : t('cp.no_picture_err')
    }
    timer = setTimeout(tick, document.hidden ? every * 3 : every)
  }
  void tick()
}

const message = computed(() => {
  if (problem.value) return problem.value
  if (how.value === 'picture' || (how.value === 'snapshot' && snapshot.value)) return null
  if (hasVideo.value) return null
  const s = status.value
  if (s.state === 'retrying') return s.message ? t('cp.retrying_why', { why: s.message }) : t('cp.retrying')
  if (s.state === 'waiting') return s.message ?? t('cp.waiting')
  if (how.value === 'snapshot' && noSnapshots.value) return null
  return t('cp.connecting')
})
const label = computed(() =>
  ({ webrtc: t('cp.live'), stream: t('cp.live'), snapshot: props.live ? t('cp.snapshots') : null, picture: null })[how.value ?? 'picture'] ?? null,
)
const name = computed(() => (entity.value?.attributes.friendly_name as string | undefined) ?? props.entityId)

// Pause when the page is hidden; come back when it's shown.
function onVisibility() {
  if (document.hidden && props.live) stopAll()
  else if (!document.hidden && props.live && !stopPlayback) void start()
}

onMounted(() => {
  void start()
  document.addEventListener('visibilitychange', onVisibility)
})
onBeforeUnmount(() => {
  document.removeEventListener('visibilitychange', onVisibility)
  stopAll()
  if (talkProblemTimer) clearTimeout(talkProblemTimer)
})
watch(() => [props.entityId, props.live], () => {
  webrtcFailed = false
  noSnapshots.value = false
  canTalk.value = false
  soundOn.value = false
  if (video.value) video.value.muted = true
  session = null
  void start()
})
watch([() => !!entity.value, () => entity.value?.state === 'unavailable'], (state, old) => {
  if (state.some((value, i) => value !== old[i])) void start()
})
</script>

<template>
  <div class="cam" :class="fit">
    <video v-show="how === 'webrtc'" ref="video" muted playsinline autoplay :aria-label="t('cp.live_label', { name })" @playing="hasVideo = true" />
    <canvas v-show="how === 'stream' && hasVideo" ref="canvas" role="img" :aria-label="t('cp.live_label', { name })" />
    <img v-if="how === 'snapshot' && snapshot" :src="snapshot" :alt="t('cp.picture_label', { name })" @error="problem = t('cp.no_picture_err')" />
    <img v-else-if="how === 'picture' && picture" :src="picture" :alt="t('cp.picture_label', { name })" />
    <div v-if="how === 'picture' && !picture" class="note"><Icon name="camera" :size="26" /><span>{{ t('cp.no_picture', { name }) }}</span></div>
    <div v-else-if="how === 'snapshot' && noSnapshots && !live" class="note"><Icon name="play" :size="26" /><span>{{ t('cp.tap_live') }}</span></div>
    <div v-else-if="message" class="note" :class="{ bad: problem || status.state === 'retrying' }" role="status">
      <Icon :name="problem || status.state === 'retrying' ? 'alert' : 'camera'" :size="26" />
      <span>{{ message }}</span>
    </div>
    <span v-if="label && !message" class="badge" :title="how === 'webrtc' ? 'WebRTC' : how === 'stream' ? t('cp.streamed') : t('cp.snapshot_hint')">
      <span class="dot" />{{ label }}
    </span>
    <div v-if="live && (how === 'webrtc' || how === 'stream') && (soundAvailable || canTalk)" class="controls">
      <button
        v-if="soundAvailable"
        type="button"
        class="ctl sound"
        :aria-pressed="soundOn"
        :aria-label="soundOn ? t('cp.sound_off') : t('cp.sound_on')"
        :title="soundOn ? t('cp.sound_off') : t('cp.sound_on')"
        @click.stop="toggleSound"
      >
        <Icon :name="soundOn ? 'volume' : 'mute'" :size="18" />
        <NewPip id="camera-sound" />
      </button>
      <button
        v-if="canTalk"
        type="button"
        class="ctl talk"
        :class="talking"
        :aria-pressed="talking === 'on'"
        :aria-label="talking === 'on' ? t('cp.talking') : t('cp.talk')"
        :title="t('cp.talk')"
        @pointerdown.prevent.stop="talkPointerDown"
        @pointerup="talkUp"
        @pointerleave="talkUp"
        @pointercancel="talkUp"
        @click.stop
        @contextmenu.prevent
        @keydown="talkKey($event, true)"
        @keyup="talkKey($event, false)"
        @blur="talkUp"
      >
        <Icon name="mic" :size="18" />
        <span v-if="talking !== 'off'" class="ctl-label">{{ talking === 'on' ? t('cp.talking') : t('cp.talk_starting') }}</span>
        <NewPip id="camera-talk" />
      </button>
    </div>
    <div v-if="talkProblem" class="talk-problem" role="alert">{{ talkProblem }}</div>
  </div>
</template>

<style scoped>
.cam {
  position: relative;
  width: 100%;
  height: 100%;
  min-height: 120px;
  overflow: hidden;
  background: #000;
  color: #fff;
}
video,
canvas,
img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: contain;
}
.cover video,
.cover canvas,
.cover img {
  object-fit: cover;
}
.note {
  position: absolute;
  inset: 0;
  display: grid;
  place-content: center;
  justify-items: center;
  gap: 8px;
  padding: 16px;
  text-align: center;
  font-size: var(--t-s);
  color: rgba(255, 255, 255, 0.82);
}
.note.bad {
  color: #ffd27a;
}
.badge {
  position: absolute;
  top: 10px;
  left: 10px;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 3px 9px;
  border-radius: var(--radius-pill);
  background: rgba(0, 0, 0, 0.55);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  letter-spacing: 0.02em;
}
.controls {
  position: absolute;
  right: 10px;
  bottom: 10px;
  display: flex;
  gap: 8px;
}
.ctl {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 36px;
  min-height: 36px;
  padding: 0 9px;
  justify-content: center;
  border: 0;
  border-radius: var(--radius-pill);
  background: rgba(0, 0, 0, 0.55);
  color: #fff;
  font: inherit;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  cursor: pointer;
  touch-action: none;
  user-select: none;
  -webkit-user-select: none;
  -webkit-touch-callout: none;
}
.ctl:hover {
  background: rgba(0, 0, 0, 0.7);
}
.ctl:focus-visible {
  outline: 2px solid #fff;
  outline-offset: 2px;
}
.ctl.talk.starting {
  background: rgba(255, 210, 122, 0.35);
}
.ctl.talk.on {
  background: #d93b3b;
}
.talk-problem {
  position: absolute;
  left: 10px;
  right: 10px;
  bottom: 56px;
  padding: 6px 10px;
  border-radius: var(--radius-pill);
  background: rgba(0, 0, 0, 0.7);
  color: #ffd27a;
  font-size: var(--t-xs);
  text-align: center;
}
.dot {
  width: 7px;
  height: 7px;
  border-radius: var(--radius-dot);
  background: #ff4d4d;
}
</style>
