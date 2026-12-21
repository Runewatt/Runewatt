<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { newOn } from '@/news'
import { t } from '@/i18n'
import { matchesAll, queryWords } from '@/settings/model'
import { useSettingsPages, type SettingsPage } from '@/settings/pages'
import AboutView from './AboutView.vue'
import AppearanceView from './AppearanceView.vue'
import ConnectionView from './ConnectionView.vue'
import ServerSettingsView from './ServerSettingsView.vue'

type NavPage = SettingsPage

const route = useRoute()
const router = useRouter()
const { groups, pages: allPages, refresh } = useSettingsPages()
onMounted(() => void refresh())

const current = computed(() => allPages.value.find((p) => p.to === route.path.replace(/\/$/, '')) ?? null)

// Overlay scroll indicator: native wheel, touch and keyboard scrolling remain on the nav.
const categoryNav = ref<HTMLElement | null>(null)
const thumb = ref({ height: 0, top: 0 })
const scrolling = ref(false)
let fadeTimer: ReturnType<typeof setTimeout> | undefined
let navResize: ResizeObserver | undefined
let drag: { y: number; scroll: number } | null = null
function measureNav() {
  const nav = categoryNav.value
  if (!nav || nav.scrollHeight <= nav.clientHeight || !nav.clientHeight) {
    thumb.value = { height: 0, top: 0 }
    return
  }
  const height = Math.max(24, nav.clientHeight * nav.clientHeight / nav.scrollHeight)
  thumb.value = { height, top: (nav.clientHeight - height) * nav.scrollTop / (nav.scrollHeight - nav.clientHeight) }
}
function onNavScroll() {
  measureNav()
  scrolling.value = true
  clearTimeout(fadeTimer)
  if (!drag) fadeTimer = setTimeout(() => { scrolling.value = false }, 1000)
}
function startThumbDrag(event: PointerEvent) {
  if (event.button !== 0 || !categoryNav.value) return
  event.preventDefault()
  drag = { y: event.clientY, scroll: categoryNav.value.scrollTop }
  ;(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId)
  onNavScroll()
}
function moveThumb(event: PointerEvent) {
  const nav = categoryNav.value
  if (!drag || !nav) return
  const travel = nav.clientHeight - thumb.value.height
  if (travel > 0) nav.scrollTop = drag.scroll + (event.clientY - drag.y) * (nav.scrollHeight - nav.clientHeight) / travel
}
function endThumbDrag() {
  drag = null
  onNavScroll()
}
async function observeNav() {
  await nextTick()
  navResize?.disconnect()
  const nav = categoryNav.value
  if (nav) {
    navResize?.observe(nav)
    for (const group of nav.children) navResize?.observe(group)
  }
  measureNav()
}
onMounted(() => {
  if (typeof ResizeObserver !== 'undefined') navResize = new ResizeObserver(measureNav)
  void observeNav()
})
watch(groups, observeNav, { flush: 'post' })
onBeforeUnmount(() => { navResize?.disconnect(); clearTimeout(fadeTimer) })

// ---- find ----
const query = ref('')
const words = computed(() => queryWords(query.value))
const searching = computed(() => words.value.length > 0)
const results = ref<HTMLElement | null>(null)
const content = ref<HTMLElement | null>(null)
watch(() => route.path, () => { if (content.value) content.value.scrollTop = 0 })
const nothing = ref(false)
const findBox = ref<HTMLInputElement | null>(null)

/** Hide every top-level section that doesn't contain all the words (a page whose name matches keeps all of its own). */
function filter() {
  const root = results.value
  if (!root) return
  let found = 0
  for (const page of root.querySelectorAll<HTMLElement>('[data-page]')) {
    const pageHit = matchesAll(`${page.dataset.label} ${page.dataset.blurb}`, words.value)
    const secs = [...page.querySelectorAll<HTMLElement>('.found-body section')].filter((s) => !s.parentElement?.closest('section'))
    let shown = 0
    for (const s of secs) {
      const hit = pageHit || matchesAll(`${s.getAttribute('aria-label') ?? ''} ${s.textContent ?? ''}`, words.value)
      s.classList.toggle('unfound', !hit)
      if (hit) shown++
    }
    const any = shown > 0 || (pageHit && secs.length === 0)
    page.dataset.found = String(any)
    if (any) found++
  }
  nothing.value = found === 0
}

let observer: MutationObserver | null = null
watch(
  [words, results],
  async () => {
    await nextTick()
    filter()
    observer?.disconnect()
    observer = null
    // Pages load their content after they mount; filter again when it arrives.
    if (results.value) {
      observer = new MutationObserver(() => filter())
      observer.observe(results.value, { childList: true, subtree: true, characterData: true })
    }
  },
  { flush: 'post' },
)
onBeforeUnmount(() => observer?.disconnect())

function open(p: NavPage) {
  query.value = ''
  void router.push(p.to)
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape' && query.value) {
    e.preventDefault()
    query.value = ''
  }
}

function onGlobalKey(e: KeyboardEvent) {
  const t = e.target as HTMLElement | null
  const typing = t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable)
  if (e.key === '/' && !typing && !e.metaKey && !e.ctrlKey) {
    e.preventDefault()
    findBox.value?.focus()
  }
}
onMounted(() => window.addEventListener('keydown', onGlobalKey))
onBeforeUnmount(() => window.removeEventListener('keydown', onGlobalKey))
</script>

<template>
  <div class="settings">
    <aside class="side">
      <h1>{{ t('nav.settings') }}</h1>
      <label class="find">
        <Icon name="search" :size="18" />
        <span class="visually-hidden">{{ t('sl.find') }}</span>
        <input
          ref="findBox"
          v-model="query"
          type="search"
          :placeholder="t('sl.find')"
          autocomplete="off"
          data-1p-ignore
          spellcheck="false"
          data-testid="settings-find"
          @keydown="onKey"
        />
        <kbd v-if="!query" aria-hidden="true">/</kbd>
      </label>
      <div class="nav-scroll">
      <nav ref="categoryNav" :aria-label="t('sl.pages')" @scroll.passive="onNavScroll">
        <div v-for="g in groups" :key="g.title" class="group">
          <p class="group-title">{{ g.title }}</p>
          <a
            v-for="p in g.pages"
            :key="p.id"
            :href="p.to"
            class="nav-item"
            :class="{ current: !searching && current?.id === p.id }"
            :aria-current="!searching && current?.id === p.id ? 'page' : undefined"
            @click.prevent="open(p)"
          >
            <Icon :name="p.icon" :size="18" />
            <span>{{ p.label }}</span>
            <NewPip :ids="newOn(p.to)" />
          </a>
        </div>
      </nav>
      <div v-if="thumb.height" class="nav-thumb" :class="{ visible: scrolling }" aria-hidden="true"
        :style="{ height: `${thumb.height}px`, transform: `translateY(${thumb.top}px)` }"
        @pointerdown="startThumbDrag" @pointermove="moveThumb" @pointerup="endThumbDrag" @pointercancel="endThumbDrag" />
      </div>
    </aside>

    <div ref="content" class="main" role="region" tabindex="0" data-route-focus :aria-label="current?.label ?? t('nav.settings')">
      <div v-if="searching" ref="results" class="results" aria-live="polite">
        <div v-for="p in allPages" :key="p.id" class="found-page" :data-page="p.id" :data-label="p.label" :data-blurb="p.blurb" data-found="true">
          <button type="button" class="found-head" @click="open(p)">
            <Icon :name="p.icon" :size="18" />
            <span class="found-label">{{ p.label }}</span>
            <span class="found-blurb">{{ p.blurb }}</span>
            <Icon name="chevron" :size="16" />
          </button>
          <div v-if="p.body" class="found-body">
            <AppearanceView v-if="p.body === 'appearance'" />
            <ServerSettingsView v-else-if="p.body === 'server'" :page="p.id" />
            <AboutView v-else-if="p.body === 'about'" />
            <ConnectionView v-else />
          </div>
        </div>
        <p v-if="nothing" class="nothing">{{ t('sl.nothing', { q: query.trim() }) }}</p>
      </div>
      <template v-else>
        <header v-if="current && !current.ownHead" class="page-head">
          <h2>{{ current.label }}</h2>
          <p>{{ current.blurb }}</p>
        </header>
        <RouterView />
      </template>
    </div>
  </div>
</template>

<style scoped>
.settings {
  /* Keep the controls steady while trying theme typography; previews use their own fonts. */
  --font-body: 'Atkinson Hyperlegible', ui-sans-serif, system-ui, sans-serif;
  --font-display: 'Bricolage Grotesque Variable', ui-sans-serif, system-ui, sans-serif;
  --label-font: var(--font-body);
  --label-transform: none;
  --label-caps: normal;
  --label-tracking: normal;
  font-family: var(--font-body);
  display: grid;
  grid-template-columns: clamp(240px, 24ch, 320px) minmax(0, 1fr);
  flex: 1 1 0;
  min-height: 0;
  min-width: 0;
  overflow: hidden;
  align-items: stretch;
}
.main {
  position: relative;
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior-y: contain;
  scrollbar-gutter: stable;
  padding: 16px clamp(16px, 3vw, 40px) 24px;
}
.side {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  grid-template-rows: auto auto minmax(0, 1fr);
  min-width: 0;
  min-height: 0;
  overflow: hidden;
  padding: 16px 16px 0;
  border-right: 1px solid var(--line);
  gap: 12px;
}
.nav-scroll { position: relative; min-height: 0; min-width: 0; }
.nav-thumb {
  position: absolute;
  top: 0;
  right: 0;
  width: 12px;
  opacity: 0;
  pointer-events: none;
  touch-action: none;
  transition: opacity 220ms ease-out;
}
.nav-thumb::before {
  content: '';
  position: absolute;
  inset: 0 3px;
  border-radius: var(--radius-pill);
  background: var(--ink-muted);
}
.nav-thumb.visible { opacity: 0.7; pointer-events: auto; }
@media (prefers-reduced-motion: reduce) { .nav-thumb { transition: none; } }
.side nav {
  height: 100%;
  padding-right: 12px;
  padding-bottom: var(--nav-bottom-clearance);
  scroll-padding-bottom: var(--nav-bottom-clearance);
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior-y: contain;
  scrollbar-width: none;
}
.side nav::-webkit-scrollbar { display: none; }
.side h1 {
  font-size: var(--t-2xl, 1.6rem);
  font-stretch: 85%;
}
.find {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 12px;
  min-height: 44px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
  color: var(--ink-muted);
}
.find:focus-within {
  border-color: var(--accent);
}
.find input {
  flex: 1;
  min-width: 0;
  background: transparent;
  border: none;
  outline: none;
  color: var(--ink);
}
.find kbd {
  font-size: var(--t-xs);
  padding: 1px 7px;
  border-radius: 6px;
  border: 1px solid var(--line);
}
.group {
  display: grid;
  gap: 2px;
  margin-bottom: 10px;
}
.group:last-child {
  margin-bottom: 0;
}
.group-title {
  margin: 0 0 4px 12px;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  text-transform: uppercase;
  letter-spacing: 0.06em;
  color: var(--ink-muted);
}
.nav-item {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 40px;
  padding: 0 12px;
  border-radius: var(--radius-m);
  color: var(--ink-muted);
  text-decoration: none;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  transition:
    background-color 160ms,
    color 160ms;
}
.nav-item > span {
  min-width: 0;
  overflow-wrap: anywhere;
}
.nav-item > svg { flex-shrink: 0; }
.nav-item:hover {
  color: var(--ink);
  background: var(--surface-2);
}
.nav-item.current {
  background: var(--chosen);
  color: var(--chosen-ink);
}
.page-head {
  margin-bottom: 16px;
}
.page-head h2 {
  font-size: var(--t-2xl, 1.6rem);
}
.page-head p {
  margin: 4px 0 0;
  color: var(--ink-muted);
}
.results {
  display: grid;
  gap: 32px;
}
.found-page[data-found='false'] {
  display: none;
}
.found-page :deep(section.unfound) {
  display: none;
}
.found-head {
  display: flex;
  align-items: baseline;
  gap: 10px;
  width: 100%;
  margin-bottom: 14px;
  padding: 0;
  text-align: left;
  color: var(--ink);
}
.found-head:hover .found-label {
  text-decoration: underline;
}
.found-label {
  font-size: var(--t-l);
  font-weight: var(--weight-strong);
}
.found-blurb {
  flex: 1;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.nothing {
  color: var(--ink-muted);
}
@media (max-width: 860px), (max-height: 500px) and (pointer: coarse) {
  .settings {
    grid-template-columns: minmax(0, 1fr);
    gap: 12px;
    overflow: visible;
    flex: initial;
  }
  .main { overflow: visible; padding: 0; scrollbar-gutter: auto; }
  .side {
    position: static;
    max-height: none;
    grid-template-rows: none;
    padding: 0;
    border: 0;
    overflow: visible;
  }
  .nav-thumb { display: none; }
  .side nav {
    height: auto;
    padding-right: 0;
    padding-bottom: 0;
    scroll-padding-bottom: 0;
    display: flex;
    gap: 4px;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-gutter: auto;
    scrollbar-width: none;
  }
  .group {
    display: flex;
    gap: 4px;
    margin: 0;
  }
  .group-title {
    display: none;
  }
  .nav-item {
    white-space: nowrap;
  }
}
/* Phones: the app bar names the page and the menu lists every Settings page. */
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .side h1,
  .nav-scroll,
  .find kbd {
    display: none;
  }
  /* Only the find box sits above the page here: give the page's heading room to start. */
  .settings {
    gap: 24px;
  }
}
</style>
