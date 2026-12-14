<script setup lang="ts">
// A slideshow: the pictures of a picture source (pictureSources.ts), one after another. The next
// picture loads (and decodes) before it's shown; nothing moves while the page is hidden.
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card, SourceItem, SourceItems } from '../types'
import { pictureSrc, pictureWidth, usePictureSources } from '../pictureSources'
import { useHass } from '@/stores/hass'
import { locale, t } from '@/i18n'

const props = defineProps<{ card: Card }>()
const store = usePictureSources()
const hass = useHass()

/** How often the list is asked for again (new pictures in a folder, a fresh token). */
const RELIST_MS = 10 * 60_000
const FADE_MS = 1200

const opt = computed(() => props.card.options ?? {})
const seconds = computed(() => opt.value.interval ?? 30)
const contain = computed(() => opt.value.fit === 'contain')
const reduced = ref(typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches)
const fade = computed(() => opt.value.crossfade !== false && !reduced.value)

const list = shallowRef<SourceItems | null>(null)
const order = shallowRef<SourceItem[]>([])
const failed = ref(false)
const loaded = ref(false)
let listedAt = 0
let at = -1

interface Shown {
  key: number
  src: string
  item: SourceItem
}
/** The picture showing, and the one fading out under it. */
const shown = ref<Shown | null>(null)
const leaving = ref<Shown | null>(null)
let keys = 0

const root = ref<HTMLElement | null>(null)
const width = ref(960)
let resize: ResizeObserver | null = null

function arrange(items: SourceItem[]): SourceItem[] {
  const out = [...items]
  const how = opt.value.order ?? 'shuffle'
  if (how === 'name') out.sort((a, b) => a.name.localeCompare(b.name, locale.value, { numeric: true }))
  else if (how === 'newest') out.sort((a, b) => (b.date ?? '').localeCompare(a.date ?? ''))
  else
    for (let i = out.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1))
      ;[out[i], out[j]] = [out[j]!, out[i]!]
    }
  return out
}

async function relist() {
  const source = opt.value.source
  if (!source) return
  const got = await store.items(source)
  listedAt = Date.now()
  failed.value = !got
  loaded.value = true
  list.value = got
  order.value = got ? arrange(got.items) : []
  at = -1
}

/** Load and decode a picture before it's shown; null if it won't. */
function preload(src: string): Promise<boolean> {
  if (typeof Image === 'undefined') return Promise.resolve(true)
  const img = new Image()
  img.src = src
  return (typeof img.decode === 'function' ? img.decode() : new Promise((ok, no) => ((img.onload = ok), (img.onerror = no)))).then(
    () => true,
    () => false,
  )
}

let next: Promise<Shown | null> | null = null
function prepare(): Promise<Shown | null> {
  const l = list.value
  const items = order.value
  if (!l || !items.length) return Promise.resolve(null)
  const i = (at + 1) % items.length
  const item = items[i]!
  const src = pictureSrc(l, item, pictureWidth(width.value), hass.httpSession?.()?.baseUrl)
  if (!src) return Promise.resolve(null)
  return preload(src).then((ok) => {
    at = i
    return ok ? { key: ++keys, src, item } : null
  })
}

let fadeTimer: ReturnType<typeof setTimeout> | null = null
async function advance() {
  const wrapped = order.value.length > 0 && at >= order.value.length - 1
  const tokenEnds = list.value ? list.value.expires * 1000 - Date.now() < 2 * 60_000 : true
  if (!list.value || wrapped || tokenEnds || Date.now() - listedAt > RELIST_MS) {
    await relist()
    next = null
  }
  const got = await (next ?? prepare())
  next = null
  if (got) {
    leaving.value = fade.value ? shown.value : null
    shown.value = got
    if (fadeTimer) clearTimeout(fadeTimer)
    if (leaving.value) fadeTimer = setTimeout(() => (leaving.value = null), FADE_MS)
  }
  // The one after, loading while this one shows.
  if (order.value.length > 1) next = prepare()
}

let timer: ReturnType<typeof setTimeout> | null = null
let stopped = false
function schedule() {
  if (timer) clearTimeout(timer)
  if (stopped || document.hidden) return
  timer = setTimeout(async () => {
    await advance()
    schedule()
  }, seconds.value * 1000)
}
function onVisibility() {
  if (document.hidden) {
    if (timer) clearTimeout(timer)
    timer = null
  } else schedule()
}

async function restart() {
  shown.value = null
  leaving.value = null
  next = null
  await relist()
  await advance()
  schedule()
}

// The time and date over the picture.
const now = ref(new Date())
let clockTimer: ReturnType<typeof setInterval> | null = null
const clockTime = computed(() => new Intl.DateTimeFormat(locale.value, { hour: 'numeric', minute: '2-digit' }).format(now.value))
const clockDate = computed(() => new Intl.DateTimeFormat(locale.value, { weekday: 'long', month: 'long', day: 'numeric' }).format(now.value))

const caption = computed(() => {
  const c = opt.value.caption
  const item = shown.value?.item
  if (!c || !item) return ''
  const date = item.date ? new Intl.DateTimeFormat(locale.value, { dateStyle: 'medium' }).format(new Date(item.date)) : ''
  return [c !== 'date' ? item.name : '', c !== 'name' ? date : ''].filter(Boolean).join(' · ')
})
const empty = computed(() => (failed.value ? t('slide.unavailable') : t('slide.empty')))

onMounted(() => {
  if (root.value && typeof ResizeObserver !== 'undefined') {
    resize = new ResizeObserver(([e]) => e && (width.value = Math.max(e.contentRect.width, e.contentRect.height * 1.5)))
    resize.observe(root.value)
  }
  document.addEventListener('visibilitychange', onVisibility)
  if (opt.value.clock) clockTimer = setInterval(() => (now.value = new Date()), 15_000)
  void restart()
})
onBeforeUnmount(() => {
  stopped = true
  resize?.disconnect()
  document.removeEventListener('visibilitychange', onVisibility)
  for (const x of [timer, fadeTimer]) if (x) clearTimeout(x)
  if (clockTimer) clearInterval(clockTimer)
})
watch(() => [opt.value.source, opt.value.order], () => void restart())
watch(seconds, schedule)
</script>

<template>
  <div ref="root" class="dcard slideshow" :class="{ contain, fade }" data-testid="slideshow">
    <template v-for="p in [leaving, shown]" :key="p?.key ?? 'none'">
      <div v-if="p" class="slide" :class="{ out: p === leaving }">
        <img v-if="contain" class="blur" :src="p.src" alt="" aria-hidden="true" />
        <img class="pic" :src="p.src" :alt="p.item.name" />
      </div>
    </template>
    <div v-if="!shown && loaded" class="ph">
      <Icon name="image" :size="28" />
      <span>{{ empty }}</span>
    </div>
    <span v-if="card.title" class="dcard-title over">{{ card.title }}</span>
    <div v-if="opt.clock" class="clock" aria-hidden="true">
      <span v-if="opt.clock !== 'date'" class="time">{{ clockTime }}</span>
      <span v-if="opt.clock !== 'time'" class="date">{{ clockDate }}</span>
    </div>
    <span v-if="caption" class="caption">{{ caption }}</span>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.slideshow {
  padding: 0;
  overflow: hidden;
  background: #000;
  color: #fff;
}
.slide {
  position: absolute;
  inset: 0;
  overflow: hidden;
}
.fade .slide:not(.out) {
  animation: slide-in 1.2s ease both;
}
@keyframes slide-in {
  from {
    opacity: 0;
  }
}
.slide img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.contain .pic {
  object-fit: contain;
}
/* Behind a contained picture: itself, blurred, filling the card. */
.blur {
  filter: blur(28px) brightness(0.7);
  transform: scale(1.15);
}
.ph {
  margin: auto;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  padding: 16px;
  text-align: center;
  color: rgb(255 255 255 / 0.75);
  font-size: var(--t-s);
}
.over,
.clock,
.caption {
  position: absolute;
  z-index: 1;
  text-shadow: 0 1px 3px rgb(0 0 0 / 0.7);
}
.over {
  top: 12px;
  left: 14px;
  color: #fff;
}
.clock {
  right: 16px;
  bottom: 14px;
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  line-height: 1.1;
}
.clock .time {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: clamp(1.6rem, 9cqi, 4.4rem);
  font-variant-numeric: tabular-nums;
}
.clock .date {
  font-size: clamp(0.85rem, 2.6cqi, 1.3rem);
}
.caption {
  left: 14px;
  bottom: 14px;
  max-width: 60%;
  font-size: var(--t-s);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
@media (prefers-reduced-motion: reduce) {
  .fade .slide:not(.out) {
    animation: none;
  }
}
</style>
