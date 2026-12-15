<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import NewPip from '../NewPip.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useNow } from '@/composables/useNow'
import { useMediaArt } from '@/composables/useMediaArt'
import { entityName, stateLabel, tileCode } from '@/utils/entity'
import { mediaCan, MEDIA } from '@/utils/media'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()
const now = useNow(500)

const a = computed(() => props.entity.attributes)
const name = computed(() => entityName(props.entity, props.areaName))
const code = computed(() => tileCode(props.entity.entity_id))
const playing = computed(() => props.entity.state === 'playing')
const idle = computed(() => !['playing', 'paused'].includes(props.entity.state))
/** Off or gone: nothing to control, so the card shrinks to a line. */
const dark = computed(() => ['off', 'unavailable', 'unknown', 'standby'].includes(props.entity.state))
const picture = useMediaArt(computed(() => props.entity))
const pictureFailed = ref(false)
/** The picture's own shape, kept between a 2:3 poster and a 16:9 still, so neither is cut to a square. */
const ratio = ref(1)
watch(picture, () => {
  pictureFailed.value = false
  ratio.value = 1
})
function onArt(e: Event) {
  const img = e.target as HTMLImageElement
  if (img.naturalWidth && img.naturalHeight) ratio.value = Math.min(16 / 9, Math.max(2 / 3, img.naturalWidth / img.naturalHeight))
}
const can = (bit: number) => mediaCan(props.entity, bit)
/** Off but able to turn on: the card offers that instead of controls. */
const canWake = computed(() => ['off', 'standby'].includes(props.entity.state) && can(MEDIA.TURN_ON))
const canPlayPause = computed(() => (playing.value ? can(MEDIA.PAUSE) : can(MEDIA.PLAY) || can(MEDIA.PAUSE)))
/** Some players only stop (a live stream): stop stands in for pause. */
const stopInstead = computed(() => playing.value && !can(MEDIA.PAUSE) && can(MEDIA.STOP))
const canSeek = computed(() => can(MEDIA.SEEK) && !idle.value)
const muted = computed(() => a.value.is_volume_muted === true)
const hasControls = computed(
  () => canPlayPause.value || stopInstead.value || can(MEDIA.PREVIOUS_TRACK) || can(MEDIA.NEXT_TRACK) || can(MEDIA.VOLUME_SET) || can(MEDIA.VOLUME_STEP),
)
/** Under the title: the artist, else the show and episode, else the app. */
const subtitle = computed(() => {
  const v = a.value
  if (v.media_artist) return String(v.media_artist)
  if (v.media_series_title) {
    const se = v.media_season != null && v.media_episode != null ? ` · S${v.media_season} E${v.media_episode}` : ''
    return `${v.media_series_title}${se}`
  }
  return String(v.app_name ?? v.source ?? '')
})
/** The title, else the app it's in, else what it's doing ("Playing"): a PC or console playing
 *  something it won't name isn't an "unknown track". */
const title = computed(() => String(a.value.media_title ?? a.value.app_name ?? a.value.source ?? stateLabel(props.entity)))
/** While idle: what it's on, or its state. */
const idleLine = computed(() => String(a.value.app_name ?? a.value.source ?? stateLabel(props.entity)))
const duration = computed(() => Number(a.value.media_duration ?? 0))
const position = computed(() => {
  const base = Number(a.value.media_position ?? 0)
  if (!playing.value) return base
  const updated = Date.parse(String(a.value.media_position_updated_at ?? ''))
  return Math.min(duration.value, base + (Number.isFinite(updated) ? (now.value - updated) / 1000 : 0))
})
const progress = computed(() => (duration.value ? (position.value / duration.value) * 100 : 0))
const fmt = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`

// Deterministic "cover art" from the album name: two hues and an angle. No external images.
const art = computed(() => {
  const seed = String(a.value.media_album_name ?? a.value.media_title ?? 'x')
  let h = 0
  for (const c of seed) h = (h * 31 + c.charCodeAt(0)) >>> 0
  const h1 = h % 360
  const h2 = (h1 + 40 + (h % 80)) % 360
  return `linear-gradient(${h % 180}deg, hsl(${h1} 70% 58%), hsl(${h2} 65% 38%))`
})

const vol = ref(Number(a.value.volume_level ?? 0) * 100)
const draggingVol = ref(false)
watch(
  () => a.value.volume_level,
  (v) => {
    if (!draggingVol.value) vol.value = Number(v ?? 0) * 100
  },
)
let vt: ReturnType<typeof setTimeout> | null = null
function onVol(e: Event) {
  draggingVol.value = true
  vol.value = Number((e.target as HTMLInputElement).value)
  if (vt) clearTimeout(vt)
  vt = setTimeout(() => {
    hass.callService('media_player', 'volume_set', { volume_level: vol.value / 100 }, { entity_id: props.entity.entity_id }, { quiet: true }).catch(() => {})
    draggingVol.value = false
  }, 200)
}
const call = (svc: string, optimisticState?: string, data?: Record<string, unknown>, attributes?: Record<string, unknown>) =>
  hass
    .callService(
      'media_player',
      svc,
      data,
      { entity_id: props.entity.entity_id },
      optimisticState ? { optimistic: { entity_id: props.entity.entity_id, state: optimisticState, attributes: attributes && { ...a.value, ...attributes } } } : undefined,
    )
    .catch(() => {})
const toggleMute = () => call('volume_mute', props.entity.state, { is_volume_muted: !muted.value }, { is_volume_muted: !muted.value })
/** Dragging the progress bar: where it's held, sent when let go. */
const seeking = ref<number | null>(null)
function onSeek(e: Event, done: boolean) {
  const v = Number((e.target as HTMLInputElement).value)
  if (!done) {
    seeking.value = v
    return
  }
  seeking.value = null
  void call('media_seek', props.entity.state, { seek_position: v }, { media_position: v, media_position_updated_at: new Date().toISOString() })
}
const shownPosition = computed(() => seeking.value ?? position.value)
</script>

<template>
  <article class="tile span-2 media" :class="{ playing, idle, dark, wide: ratio > 1.2 }" :style="{ '--art': art, '--ratio': ratio }">
    <div class="art" aria-hidden="true">
      <img v-if="picture && !pictureFailed" :src="picture" alt="" decoding="async" @load="onArt" @error="pictureFailed = true" />
      <span v-if="!idle" class="eq" :class="{ on: playing }"><i></i><i></i><i></i><i></i></span>
    </div>
    <div class="body">
      <div class="head">
        <span v-if="!idle" class="where"><span class="tile-tag" aria-hidden="true">{{ code }}</span> {{ name }}<NewPip v-if="picture" id="media-art" /></span>
        <template v-else>
          <span class="idle-text">
            <span class="title">{{ name }}</span>
            <span class="artist">{{ idleLine }}</span>
          </span>
        </template>
        <button v-if="canWake" class="icon-btn wake" type="button" :aria-label="t('dt.turn_on_name', { name })" @click="call('turn_on', 'on')"><Icon name="power" :size="18" /></button>
        <button class="icon-btn" type="button" :aria-label="t('dt.details', { name })" @click="ui.openEntity(entity.entity_id)"><Icon name="chevron" :size="18" /></button>
      </div>
      <template v-if="!idle">
        <p class="title">{{ title }}</p>
        <p class="artist">{{ subtitle === title ? '' : subtitle }}</p>
        <input
          v-if="duration && canSeek"
          class="range seek"
          type="range"
          min="0"
          :max="duration"
          step="1"
          :value="Math.round(shownPosition)"
          :style="{ '--pct': `${(shownPosition / duration) * 100}%`, '--fill': 'var(--ink)' }"
          :aria-label="t('dt.seek')"
          :aria-valuetext="t('dt.position', { pos: fmt(shownPosition), total: fmt(duration) })"
          @input="onSeek($event, false)"
          @change="onSeek($event, true)"
        />
        <div class="progress" v-else-if="duration" role="progressbar" :aria-label="t('cs.position')" :aria-valuenow="Math.round(position)" aria-valuemin="0" :aria-valuemax="duration" :aria-valuetext="t('dt.position', { pos: fmt(position), total: fmt(duration) })">
          <span :style="{ width: `${progress}%` }"></span>
        </div>
        <div class="times" v-if="duration"><span>{{ fmt(shownPosition) }}</span><span>{{ fmt(duration) }}</span></div>
      </template>
      <div v-if="!dark && hasControls" class="controls">
        <div v-if="can(MEDIA.PREVIOUS_TRACK) || stopInstead || canPlayPause || can(MEDIA.NEXT_TRACK)" class="transport">
        <button v-if="can(MEDIA.PREVIOUS_TRACK)" class="icon-btn" type="button" :aria-label="t('dt.prev')" @click="call('media_previous_track')"><Icon name="prev" filled /></button>
        <button v-if="stopInstead" class="play" type="button" :aria-label="t('dt.stop')" @click="call('media_stop', 'idle')"><Icon name="stop" :size="22" filled /></button>
        <button v-else-if="canPlayPause" class="play" type="button" :aria-label="playing ? t('dt.pause') : t('dt.play')" @click="call('media_play_pause', playing ? 'paused' : 'playing')">
          <Icon :name="playing ? 'pause' : 'play'" :size="22" filled />
        </button>
        <button v-if="can(MEDIA.NEXT_TRACK)" class="icon-btn" type="button" :aria-label="t('dt.next')" @click="call('media_next_track')"><Icon name="next" filled /></button>
        </div>
        <div v-if="can(MEDIA.VOLUME_SET)" class="vol">
          <button v-if="can(MEDIA.VOLUME_MUTE)" class="icon-btn mute" type="button" :aria-pressed="muted" :aria-label="muted ? t('dt.unmute') : t('dt.mute')" @click="toggleMute">
            <Icon :name="muted ? 'mdi:volume-off' : 'volume'" :size="18" />
          </button>
          <Icon v-else name="volume" :size="18" />
          <input class="range" type="range" min="0" max="100" :value="vol" :class="{ muted }" :style="{ '--pct': `${vol}%`, '--fill': muted ? 'var(--ink-muted)' : 'var(--ink)' }" :aria-label="t('cs.volume')" @input="onVol" />
        </div>
        <div v-else-if="can(MEDIA.VOLUME_STEP)" class="vol steps">
          <button v-if="can(MEDIA.VOLUME_MUTE)" class="icon-btn mute" type="button" :aria-pressed="muted" :aria-label="muted ? t('dt.unmute') : t('dt.mute')" @click="toggleMute">
            <Icon :name="muted ? 'mdi:volume-off' : 'volume'" :size="18" />
          </button>
          <button class="icon-btn" type="button" :aria-label="t('dt.volume_down')" @click="call('volume_down')"><Icon name="minus" :size="18" /></button>
          <button class="icon-btn" type="button" :aria-label="t('dt.volume_up')" @click="call('volume_up')"><Icon name="plus" :size="18" /></button>
        </div>
      </div>
    </div>
  </article>
</template>

<style scoped>
.media {
  flex-direction: row;
  gap: 16px;
  min-height: 220px;
}
.art {
  flex: none;
  width: clamp(96px, 34%, 168px);
  aspect-ratio: var(--ratio, 1);
  align-self: center;
  border-radius: var(--radius-s);
  background: var(--art);
  position: relative;
  box-shadow: 0 16px 36px -18px rgba(0, 0, 0, 0.6);
  transition: transform 500ms var(--ease-spring);
}
.playing .art {
  transform: rotate(-2deg) scale(1.02);
}
/* A 16:9 still gets more width, so it isn't a sliver. */
.wide .art {
  width: clamp(120px, 42%, 224px);
}
.playing.wide .art {
  transform: scale(1.02);
}
.art img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: cover;
  border-radius: inherit;
}
.media.idle {
  min-height: 0;
  align-items: center;
}
.idle .art {
  width: 72px;
  aspect-ratio: 1;
}
.dark .art {
  filter: grayscale(0.7) brightness(0.7);
}
.idle .body {
  gap: 4px;
}
.idle .head {
  margin: 0 -6px 0 0;
}
.idle-text {
  display: flex;
  flex-direction: column;
  min-width: 0;
}
.idle-text .title {
  font-size: var(--t-m);
}
.idle .controls {
  margin-top: 0;
}
.eq {
  position: absolute;
  left: 12px;
  bottom: 12px;
  display: flex;
  gap: 3px;
  align-items: flex-end;
  height: 18px;
}
.eq i {
  width: 4px;
  height: 4px;
  background: rgba(255, 255, 255, 0.9);
  border-radius: 2px;
}
.eq.on i {
  animation: eq 900ms ease-in-out infinite alternate;
}
.eq.on i:nth-child(2) { animation-delay: -300ms; }
.eq.on i:nth-child(3) { animation-delay: -600ms; }
.eq.on i:nth-child(4) { animation-delay: -150ms; }
@keyframes eq {
  from { height: 4px; }
  to { height: 18px; }
}
.body {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
}
.head {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin: -4px -6px 2px 0;
}
.where {
  font-size: var(--t-s);
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  font-family: var(--label-font, var(--font-body));
  text-transform: var(--label-transform, none);
  font-variant-caps: var(--label-caps, normal);
  letter-spacing: var(--label-tracking, normal);
}
.title {
  font-family: var(--font-display);
  /* Display faces drawn small, such as the pixel face, are scaled up like numbers are (themes/apply.ts). */
  font-size-adjust: var(--num-size-adjust, none);
  font-size: var(--t-l);
  font-weight: calc(var(--weight-label) + 50);
  line-height: 1.15;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.artist {
  color: var(--ink-muted);
  font-size: var(--t-s);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.seek {
  margin-top: auto;
  width: 100%;
}
.progress {
  margin-top: auto;
  height: 4px;
  border-radius: var(--bar-radius);
  background: var(--gauge-track);
  overflow: hidden;
}
.progress span {
  display: block;
  height: 100%;
  background: var(--gauge-fill);
  border-radius: inherit;
  transition: width 500ms linear;
}
.times {
  display: flex;
  justify-content: space-between;
  font-size: var(--t-xs);
  color: var(--ink-muted);
  font-variant-numeric: tabular-nums;
  margin-top: 4px;
}
/* A theme's readout window (themes/apply.ts widgetVars) makes the times a counter. */
.times span {
  font-family: var(--readout-font, inherit);
  background: var(--readout-bg, none);
  color: var(--readout-ink, inherit);
  padding: var(--readout-pad, 0);
  border-radius: var(--radius-s);
  box-shadow: var(--readout-edge, none);
}
.controls {
  display: flex;
  align-items: center;
  gap: 4px;
  margin-top: 6px;
  container-type: inline-size;
}
.transport {
  display: flex;
  align-items: var(--keys-align, center);
  gap: var(--keys-gap, 4px);
  /* A theme's key bank (themes/apply.ts widgetVars) joins prev, play and next in a frame. */
  padding: var(--keys-pad, 0);
  background: var(--keys-bg, none);
  border-radius: var(--keys-radius, 0);
  box-shadow: var(--keys-ring, none);
}
.transport .icon-btn {
  height: auto;
  min-height: 40px;
  background: var(--key-bg, none);
  border-radius: var(--key-radius, var(--radius-dot));
}
.transport .icon-btn:hover {
  background: var(--surface-2);
}
.play {
  display: grid;
  place-items: center;
  width: 48px;
  height: 48px;
  border-radius: var(--key-radius, var(--radius-dot));
  background: var(--chosen);
  color: var(--chosen-ink);
  transition: transform 180ms var(--ease-spring);
}
.play:active {
  transform: scale(0.9);
}
.vol {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-left: auto;
  color: var(--ink-muted);
  width: min(150px, 42%);
}
.vol.steps {
  width: auto;
  gap: 0;
}
.mute {
  flex: none;
  margin-left: -8px;
}
.mute[aria-pressed='true'] {
  color: var(--ink);
}
.wake {
  color: var(--ink-muted);
}
/* Too narrow for a usable slider (a phone, or wide art beside it): keep
   the mute button; the drawer has the full slider. */
@container (max-width: 250px) {
  .vol:not(.steps) .range {
    display: none;
  }
  .vol:not(.steps) {
    width: auto;
  }
}
</style>
