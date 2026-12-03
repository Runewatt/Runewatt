<script setup lang="ts">
// A theme-colored pip by something new in Runewatt (see news.ts). Given an `id`, it marks that thing; given `ids` (what's
// new on a page, or under a part of the app), it marks the way there, with how many when there's more than one. Under
// the pointer (or clicked) it says what's new, with Got it to stop pointing it out. It doesn't go by itself: what's new
// counts as seen once it's been used, dismissed here, gone to from the tray, or all marked seen.
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { isNew, markSeen, newThing } from '@/news'
import { t } from '@/i18n'

const props = defineProps<{ id?: string; ids?: string[] }>()

const shown = computed(() => (props.id ? [props.id] : (props.ids ?? [])).filter(isNew))
const count = computed(() => shown.value.length)
const things = computed(() => shown.value.map(newThing).filter((n) => !!n))
const el = ref<HTMLElement | null>(null)
const card = ref<HTMLElement | null>(null)
const open = ref(false)
const at = ref({ left: 0, top: 0 })
const cardId = `newpip-${Math.random().toString(36).slice(2, 9)}`
const intro = computed(() => things.value.some((n) => n.kind === 'intro'))
const label = computed(() => intro.value ? t('nt.first_steps') : (count.value === 1 ? t('nt.new') : t('nav.new_count', { count: count.value })))

/** Pauses before opening under a passing pointer and before closing, so the pointer can cross to the card. */
const OPEN_AFTER = 180
const CLOSE_AFTER = 260
let timer: ReturnType<typeof setTimeout> | undefined

function place() {
  const r = el.value?.getBoundingClientRect()
  if (!r) return
  const w = card.value?.offsetWidth ?? 288
  const h = card.value?.offsetHeight ?? 120
  const gap = 8
  const left = Math.min(Math.max(8, r.left + r.width / 2 - 24), window.innerWidth - w - 8)
  const below = r.bottom + gap
  const top = below + h <= window.innerHeight - 8 ? below : Math.max(8, r.top - gap - h)
  at.value = { left, top }
}
async function show() {
  clearTimeout(timer)
  if (open.value || !count.value) return
  open.value = true
  place()
  await nextTick()
  place()
}
function hide() {
  clearTimeout(timer)
  open.value = false
}
function soon(then: () => void, ms: number) {
  clearTimeout(timer)
  timer = setTimeout(then, ms)
}
function toggle() {
  if (open.value) hide()
  else void show()
}
function keep() {
  clearTimeout(timer)
}
function gotIt() {
  for (const id of shown.value) markSeen(id)
  hide()
}
function onKey(e: KeyboardEvent) {
  if (e.key !== 'Escape' || !open.value) return
  e.stopPropagation()
  e.preventDefault()
  const inCard = card.value?.contains(document.activeElement)
  hide()
  if (inCard && props.id) el.value?.focus()
}
function onScroll() {
  if (open.value) place()
}
function listen(on: boolean) {
  if (on) {
    window.addEventListener('scroll', onScroll, true)
    window.addEventListener('resize', onScroll)
    document.addEventListener('keydown', onKey, true)
  } else {
    window.removeEventListener('scroll', onScroll, true)
    window.removeEventListener('resize', onScroll)
    document.removeEventListener('keydown', onKey, true)
  }
}
watch(open, listen)
watch(count, (n) => n || hide())
onBeforeUnmount(() => {
  hide()
  listen(false)
})
</script>

<template>
  <Transition name="newpip">
    <!-- A thing's own pip is a button of its own. A page's sits in the way there, itself a link, so it's only drawn
         and shows its card under the pointer. -->
    <button
      v-if="count && id"
      ref="el"
      type="button"
      class="newpip"
      :data-new="id"
      :aria-label="label"
      :aria-expanded="open"
      :aria-controls="open ? cardId : undefined"
      @pointerenter="soon(show, OPEN_AFTER)"
      @pointerleave="soon(hide, CLOSE_AFTER)"
      @click.stop.prevent="toggle"
    />
    <span
      v-else-if="count"
      ref="el"
      class="newpip"
      :class="{ many: count > 1 }"
      role="img"
      :aria-label="label"
      :data-count="count > 1 ? count : undefined"
      @pointerenter="soon(show, OPEN_AFTER)"
      @pointerleave="soon(hide, CLOSE_AFTER)"
    />
  </Transition>
  <Teleport to="body">
    <Transition name="newcard">
      <div
        v-if="open && things.length"
        :id="cardId"
        ref="card"
        class="newcard"
        role="dialog"
        :aria-label="t(intro ? 'nt.first_steps' : 'nav.whats_new')"
        :style="{ left: `${at.left}px`, top: `${at.top}px` }"
        @pointerenter="keep"
        @pointerleave="soon(hide, CLOSE_AFTER)"
        @click.stop
      >
        <span class="kicker">{{ t(intro ? 'nt.first_steps' : 'nav.whats_new') }}</span>
        <div v-for="n in things" :key="n.id" class="thing">
          <strong>{{ n.title }}</strong>
          <p>{{ n.body }}</p>
        </div>
        <button type="button" class="btn btn-ghost got" data-testid="newpip-got-it" @click="gotIt">{{ t('nt.got_it') }}</button>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.newpip {
  --pip: var(--notice);
  display: inline-grid;
  place-items: center;
  flex: none;
  width: 10px;
  height: 10px;
  margin-inline: 6px;
  padding: 0;
  border: 0;
  border-radius: 999px;
  background: var(--pip);
  /* A theme-derived edge keeps the indicator distinct from its surroundings. */
  outline: 1px solid color-mix(in srgb, var(--notice) 65%, var(--ink));
  vertical-align: middle;
  animation: glint 2.2s ease-in-out infinite;
}
button.newpip {
  cursor: help;
  /* A bigger target than the dot itself. */
  position: relative;
}
button.newpip::before {
  content: '';
  position: absolute;
  inset: -7px;
  border-radius: 999px;
}
button.newpip:focus-visible {
  outline: 2px solid var(--focus);
  outline-offset: 2px;
}
/* Drawn rather than written, so the count isn't part of the text of what it marks (a link's name stays its own). */
.newpip.many::after {
  content: attr(data-count);
}
.newpip.many {
  width: auto;
  min-width: 18px;
  height: 18px;
  padding: 0 5px;
  font-size: 11px;
  font-weight: 700;
  line-height: 1;
  color: var(--notice-ink);
  font-variant-numeric: tabular-nums;
}
@keyframes glint {
  0%,
  100% {
    box-shadow: 0 0 0 0 color-mix(in srgb, var(--notice) 55%, transparent);
  }
  60% {
    box-shadow: 0 0 0 7px transparent;
  }
}
@media (prefers-reduced-motion: reduce) {
  .newpip {
    animation: none;
  }
}
.newpip-leave-active {
  transition:
    opacity 300ms,
    scale 300ms;
}
.newpip-leave-to {
  opacity: 0;
  scale: 0.4;
}

.newcard {
  position: fixed;
  z-index: 1000;
  display: grid;
  gap: 9px;
  width: min(18rem, calc(100vw - 16px));
  padding: 12px 14px 11px;
  border: 1px solid var(--line);
  border-top: 2px solid var(--notice);
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  color: var(--ink);
  box-shadow: var(--elev-2);
  font-size: var(--t-s);
  font-weight: 400;
  text-align: start;
  text-transform: none;
  letter-spacing: normal;
  white-space: normal;
}
.kicker {
  color: color-mix(in srgb, var(--notice) 65%, var(--ink));
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.04em;
  text-transform: uppercase;
}
.thing {
  display: grid;
  gap: 2px;
}
.thing + .thing {
  padding-top: 8px;
  border-top: 1px solid var(--line);
}
.thing strong {
  font-weight: 650;
}
.thing p {
  margin: 0;
  color: var(--ink-muted);
  line-height: 1.4;
}
.got {
  justify-self: end;
}
.newcard-enter-active,
.newcard-leave-active {
  transition:
    opacity 120ms,
    translate 120ms;
}
.newcard-enter-from,
.newcard-leave-to {
  opacity: 0;
  translate: 0 -3px;
}
@media (prefers-reduced-motion: reduce) {
  .newcard-enter-active,
  .newcard-leave-active {
    transition: none;
  }
}
</style>
