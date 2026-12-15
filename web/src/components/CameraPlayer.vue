<script setup lang="ts">
// Plays a camera: live (WebRTC, then the WebSocket stream, then fast snapshots) or as a
// snapshot that refreshes (`live: false`, the dashboard default, like HA's camera_view: auto).
// See src/camera/stream.ts and docs/cameras.md.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import Icon from './Icon.vue'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { playWebRtc, playWebSocket, safePicture, serverUrl, type CameraSession, type CameraStatus, type Stop } from '@/camera/stream'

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

let session: CameraSession | null = null
let stopPlayback: Stop | null = null
let timer: ReturnType<typeof setTimeout> | null = null
let generation = 0
let webrtcFailed = false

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
  hasVideo.value = false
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
  if (!props.live || session.snapshot_only) return startSnapshots(my, props.live ? 2000 : 10_000)

  if (session.webrtc && !webrtcFailed && typeof RTCPeerConnection !== 'undefined' && video.value) {
    try {
      const c = hass.conn!
      const stop = await playWebRtc(
        video.value,
        (offer) => c.sendMessagePromise<{ answer: string }>({ type: 'runewatt/camera/webrtc', entity_id: props.entityId, offer }).then((r) => r.answer),
        { onEnd: () => my === generation && retry(2000) },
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
    try {
      const stop = await playWebSocket(canvas.value, serverUrl(base(), session.stream_path, true), {
        onStatus: (s) => my === generation && (status.value = s),
        onEnd: () => my === generation && retry(2000),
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
})
watch(() => [props.entityId, props.live], () => {
  webrtcFailed = false
  noSnapshots.value = false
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
.dot {
  width: 7px;
  height: 7px;
  border-radius: var(--radius-dot);
  background: #ff4d4d;
}
</style>
