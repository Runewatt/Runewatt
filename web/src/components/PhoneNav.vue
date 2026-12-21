<script setup lang="ts">
// Phones: a top app bar (menu, the page's name once its own heading scrolls away, the page's
// actions, search) and a drawer with every place in the app. Wider screens use NavRail.
// Pages put their actions in the bar with <Teleport to="#appbar-actions" defer :disabled="!phone">.
// On a share link to several dashboards it lists only those, and nothing else.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { routeTitle } from '@/routeTitle'
import Icon from './Icon.vue'
import ApplySettings from './ApplySettings.vue'
import NewPip from './NewPip.vue'
import AttentionCount from './AttentionCount.vue'
import { ICONS, type IconName } from './icons'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useDashboards } from '@/dashboards/store'
import { useSettingsPages } from '@/settings/pages'
import { usePluginPages } from '@/plugin-ui/pageList'
import { useAppThemeVars } from '@/themes/appVars'
import { sharePath } from '@/share/link'
import { newOn, newsTray, newsAvailable, newUnder, unseen, notesTitle } from '@/news'
import { usePersistentNotes } from '@/stores/persistentNotes'
import { useAttention } from '@/stores/attention'
import { t, type Key } from '@/i18n'

const route = useRoute()
const router = useRouter()
const hass = useHass()
const ui = useUi()
const notes = usePersistentNotes()
const attention = useAttention()
/** Everything that needs the owner, for the menu button. */
const attentionTotal = computed(() => (guest.value ? 0 : Object.values(attention.counts).reduce((a, b) => a + b, 0)))
const dashboards = useDashboards()
const { groups: settingsGroups, pages: settingsPages, refresh: refreshSettings } = useSettingsPages()
const pluginPages = usePluginPages()
const appVars = useAppThemeVars()

const burger = ref<HTMLButtonElement | null>(null)
const panel = ref<HTMLElement | null>(null)

const allPlaces: { to: string; label: Key; icon: IconName }[] = [
  { to: '/energy', label: 'nav.energy', icon: 'leaf' },
  { to: '/history', label: 'nav.history', icon: 'chart' },
  { to: '/logbook', label: 'nav.logbook', icon: 'clock' },
  { to: '/entities', label: 'nav.entities', icon: 'list' },
  { to: '/automations', label: 'nav.automations', icon: 'bolt' },
  { to: '/scripts', label: 'nav.scripts', icon: 'code' },
  { to: '/scenes', label: 'nav.scenes', icon: 'sparkle' },
  { to: '/plugins', label: 'nav.plugins', icon: 'package' },
  { to: '/plugin-pages', label: 'plugin_ui.pages', icon: 'grid' },
]
// Plugin pages only once a plugin has one.
const places = computed(() => allPlaces.filter((p) => p.to !== '/plugin-pages' || pluginPages.pages.length > 0))

const guest = computed(() => hass.mode === 'share')
const dashId = computed(() => {
  if (route.name === 'share') return typeof route.params.id === 'string' && route.params.id ? route.params.id : (hass.share?.dashboards[0]?.id ?? null)
  return route.name === 'home' ? 'home' : route.name === 'dashboard' ? String(route.params.id) : null
})
// A link lists its dashboards in its own order.
const dashList = computed(() => {
  if (!guest.value) return dashboards.list
  const byId = new Map(dashboards.list.map((d) => [d.dashboard_id, d]))
  return (hass.share?.dashboards ?? []).flatMap((s) => byId.get(s.id) ?? [])
})
const homeTo = computed(() => (guest.value ? '/share' : '/'))
const settingsPage = computed(() => settingsPages.value.find((p) => p.to === route.path.replace(/\/$/, '')) ?? null)
const title = computed(() => {
  if (dashId.value) return dashboards.current?.id === dashId.value ? dashboards.current.title : dashId.value === 'home' ? t('nav.home') : ''
  if (route.path.startsWith('/settings')) return settingsPage.value?.label ?? t('nav.settings')
  return routeTitle(route.meta) || 'Runewatt'
})
const iconOf = (n?: string | null): IconName => (n && (n in ICONS || n.includes(':')) ? (n as IconName) : 'dashboard')
const dashTo = (id: string) => (guest.value ? sharePath(hass.share, id) : id === 'home' ? '/' : `/d/${id}`)
const server = computed(() => {
  if (hass.mode === 'demo') return null
  const base = hass.httpSession()?.baseUrl
  try {
    return base ? new URL(base).host : null
  } catch {
    return null
  }
})

// The page title shows in the bar once the page's own heading has scrolled out of view.
const scrolled = ref(false)
const onScroll = () => (scrolled.value = (document.getElementById('main')?.scrollTop ?? window.scrollY) > 56)
onMounted(() => {
  window.addEventListener('scroll', onScroll, { passive: true, capture: true })
  onScroll()
})
onBeforeUnmount(() => window.removeEventListener('scroll', onScroll, true))

// ---- the drawer ----
const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), [tabindex]:not([tabindex="-1"])'

watch(
  () => ui.menuOpen,
  async (open) => {
    if (open) {
      document.addEventListener('keydown', onKey)
      document.body.style.overflow = 'hidden'
      if (hass.ready && dashboards.supported === null) void dashboards.refreshList()
      if (hass.ready && !guest.value) void refreshSettings()
      await nextTick()
      const here = panel.value?.querySelector<HTMLElement>('[aria-current="page"]') ?? panel.value?.querySelector<HTMLElement>(FOCUSABLE)
      here?.focus({ preventScroll: false })
    } else {
      document.removeEventListener('keydown', onKey)
      document.body.style.overflow = ''
      burger.value?.focus()
    }
  },
)
watch(() => route.fullPath, () => (ui.menuOpen = false))
onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKey)
  if (ui.menuOpen) document.body.style.overflow = ''
})

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    e.stopPropagation()
    ui.menuOpen = false
  } else if (e.key === 'Tab' && panel.value) {
    const items = [...panel.value.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.offsetParent !== null)
    if (!items.length) return
    const first = items[0]!
    const last = items[items.length - 1]!
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault()
      last.focus()
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault()
      first.focus()
    }
  }
}

function search() {
  ui.menuOpen = false
  ui.paletteOpen = true
}
function newDashboard() {
  ui.menuOpen = false
  ui.newDashboard = true
  if (!dashId.value) void router.push('/')
}

// A swipe to the left closes the drawer.
let touchX: number | null = null
function onTouchStart(e: TouchEvent) {
  touchX = e.touches[0]?.clientX ?? null
}
function onTouchEnd(e: TouchEvent) {
  const x = e.changedTouches[0]?.clientX
  if (touchX !== null && x !== undefined && touchX - x > 60) ui.menuOpen = false
  touchX = null
}
</script>

<template>
  <header class="appbar" :class="{ scrolled }">
    <button ref="burger" class="bar-btn burger" type="button" :aria-label="attentionTotal ? `${t('nav.menu')}, ${t('nav.attention', { count: attentionTotal })}` : t('nav.menu')" aria-controls="phone-menu" :aria-expanded="ui.menuOpen" @click="ui.menuOpen = true">
      <Icon name="menu" :size="22" />
      <span v-if="attentionTotal" class="burger-count" aria-hidden="true"><AttentionCount :count="attentionTotal" :label="t('nav.attention', { count: attentionTotal })" /></span>
    </button>
    <div class="where">
      <RouterLink :to="homeTo" class="mark" :aria-label="t('nav.runewatt_home')" :tabindex="scrolled ? -1 : 0" :aria-hidden="scrolled">
        <svg viewBox="0 0 32 32" width="26" height="26" aria-hidden="true">
          <rect x="8.5" y="4.8125" width="2.875" height="22.375" fill="currentColor" />
          <path d="M8.94 8.11 16.24 12.85 9.04 17.04 22.13 27 14.21 17.71 23.76 13.15 11.38 5z" fill="currentColor" stroke="currentColor" stroke-width=".375" stroke-linejoin="round" />
        </svg>
      </RouterLink>
      <span class="title" :aria-hidden="!scrolled">{{ title }}</span>
    </div>
    <ApplySettings v-if="!guest" />
    <div id="appbar-actions" class="actions"></div>
    <button v-if="!guest && notes.list.length" class="bar-btn bell" type="button" data-testid="notes-open-phone" :aria-label="t('pn.count', { count: notes.list.length })" @click="notes.open = true">
      <Icon name="bell" :size="20" /><span class="bell-count" aria-hidden="true">{{ notes.list.length }}</span>
    </button>
    <button v-if="!guest" class="bar-btn" type="button" :aria-label="t('nav.search_button')" @click="search">
      <Icon name="search" :size="20" />
    </button>
  </header>

  <Teleport to="body">
    <Transition name="menu">
      <div v-if="ui.menuOpen" class="menu-root" data-app-theme :style="appVars">
        <div class="scrim" @click="ui.menuOpen = false"></div>
        <div id="phone-menu" ref="panel" class="drawer" role="dialog" aria-modal="true" :aria-label="t('nav.menu')" @touchstart.passive="onTouchStart" @touchend="onTouchEnd">
          <div class="head">
            <RouterLink :to="homeTo" class="brand">
              <svg viewBox="0 0 32 32" width="30" height="30" aria-hidden="true">
                <rect x="8.5" y="4.8125" width="2.875" height="22.375" fill="currentColor" />
                <path d="M8.94 8.11 16.24 12.85 9.04 17.04 22.13 27 14.21 17.71 23.76 13.15 11.38 5z" fill="currentColor" stroke="currentColor" stroke-width=".375" stroke-linejoin="round" />
              </svg>
              Runewatt
            </RouterLink>
            <button class="bar-btn" type="button" :aria-label="t('nav.close_menu')" @click="ui.menuOpen = false"><Icon name="close" :size="22" /></button>
          </div>

          <button v-if="!guest" class="search" type="button" @click="search">
            <Icon name="search" :size="18" />
            <span>{{ t('nav.search') }}</span>
          </button>

          <nav class="scroll" :aria-label="t('nav.main')">
            <p class="group">{{ t('nav.dashboards') }}</p>
            <ul>
              <li v-for="d in dashList" :key="d.dashboard_id">
                <RouterLink :to="dashTo(d.dashboard_id)" class="item" :aria-current="dashId === d.dashboard_id ? 'page' : undefined">
                  <Icon :name="iconOf(d.icon)" :size="20" />
                  <span>{{ d.title }}</span>
                </RouterLink>
              </li>
              <li v-if="!dashList.length && !guest">
                <RouterLink to="/" class="item" :aria-current="dashId === 'home' ? 'page' : undefined"><Icon name="home" :size="20" /><span>{{ t('nav.home') }}</span></RouterLink>
              </li>
              <li v-if="dashboards.supported && !guest">
                <button class="item quiet" type="button" @click="newDashboard"><Icon name="plus" :size="20" /><span>{{ t('nav.new_dashboard') }}</span></button>
              </li>
            </ul>

            <template v-if="!guest">
            <ul class="places">
              <li v-for="p in places" :key="p.to">
                <RouterLink :to="p.to" class="item" :aria-current="route.path.startsWith(p.to) ? 'page' : undefined">
                  <Icon :name="p.icon" :size="20" />
                  <span>{{ t(p.label) }}</span>
                  <NewPip :ids="newUnder(p.to)" />
                  <span v-if="attention.counts[p.to]" class="item-attn"><AttentionCount :count="attention.counts[p.to]!" :label="t('nav.attention', { count: attention.counts[p.to]! })" /></span>
                </RouterLink>
              </li>
              <li v-if="unseen.length || newsAvailable">
                <button class="item" type="button" @click="ui.menuOpen = false; newsTray = true">
                  <Icon name="sparkle" :size="20" />
                  <span>{{ notesTitle }}</span>
                  <NewPip :ids="unseen.map((n) => n.id)" />
                </button>
              </li>
            </ul>

            <p class="group">{{ t('nav.settings') }}</p>
            <template v-for="g in settingsGroups" :key="g.title">
              <ul>
                <li v-for="p in g.pages" :key="p.id">
                  <RouterLink :to="p.to" class="item" :aria-current="settingsPage?.id === p.id ? 'page' : undefined">
                    <Icon :name="p.icon" :size="20" />
                    <span>{{ p.label }}</span>
                    <NewPip :ids="newOn(p.to)" />
                  </RouterLink>
                </li>
              </ul>
            </template>
            </template>
            <p v-else class="shared-note">{{ t('nav.shared') }}</p>
          </nav>

          <div v-if="server" class="foot">
            <span class="server">{{ server }}</span>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.appbar {
  display: none;
}
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .appbar {
    position: sticky;
    top: 0;
    z-index: 40;
    display: flex;
    align-items: center;
    gap: 2px;
    height: calc(56px + env(safe-area-inset-top));
    padding: env(safe-area-inset-top) 6px 0;
    background: color-mix(in oklab, var(--bg) 80%, transparent);
    backdrop-filter: blur(16px) saturate(1.4);
    border-bottom: 1px solid transparent;
    transition: border-color 200ms;
  }
  .appbar.scrolled {
    border-bottom-color: var(--line);
  }
}
.bar-btn {
  display: grid;
  place-items: center;
  flex: none;
  width: 44px;
  height: 44px;
  border-radius: var(--radius-pill);
  color: var(--ink);
}
.bar-btn:active {
  background: var(--surface-2);
}
.bell {
  position: relative;
}
.burger {
  position: relative;
}
.burger-count {
  position: absolute;
  top: 3px;
  right: 1px;
  display: flex;
}
.item-attn {
  margin-left: auto;
  display: flex;
}
.bell-count {
  position: absolute;
  top: 4px;
  right: 2px;
  min-width: 16px;
  padding: 1px 4px;
  border-radius: var(--radius-pill);
  background: var(--notice);
  color: var(--notice-ink);
  font-size: 10px;
  font-weight: 800;
  line-height: 14px;
  text-align: center;
}
@media (hover: hover) {
  .bar-btn:hover {
    background: var(--surface-2);
  }
}
.where {
  position: relative;
  flex: 1;
  min-width: 0;
  height: 44px;
  display: flex;
  align-items: center;
}
.mark,
.title {
  position: absolute;
  left: 4px;
  right: 0;
  transition:
    opacity 180ms,
    transform 220ms var(--ease-out);
}
.mark {
  display: flex;
  color: var(--ink);
}
.title {
  font-weight: var(--weight-strong);
  font-size: var(--t-l, 1.1rem);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  opacity: 0;
  transform: translateY(6px);
  pointer-events: none;
}
.scrolled .mark {
  opacity: 0;
  transform: translateY(-6px);
  pointer-events: none;
}
.scrolled .title {
  opacity: 1;
  transform: none;
}
.actions {
  display: flex;
  align-items: center;
  gap: 2px;
}

.menu-root {
  position: fixed;
  inset: 0;
  z-index: 130;
}
.scrim {
  position: absolute;
  inset: 0;
  background: color-mix(in oklab, var(--bg) 40%, rgba(0, 0, 0, 0.5));
  backdrop-filter: blur(2px);
}
.drawer {
  position: absolute;
  top: 0;
  bottom: 0;
  left: 0;
  width: min(320px, 86vw);
  display: flex;
  flex-direction: column;
  padding: calc(8px + env(safe-area-inset-top)) 10px calc(10px + env(safe-area-inset-bottom));
  /* The menu's own colors (a theme's `nav`, themes/apply.ts navVars), the page's by default. */
  --ink: var(--nav-ink);
  --ink-muted: var(--nav-ink-muted);
  --surface: var(--nav-surface);
  --surface-2: var(--nav-hover);
  --line: var(--nav-line);
  --selection: var(--nav-selection);
  --selection-soft: var(--nav-selection-soft);
  --focus: var(--nav-focus);
  background: var(--nav-menu-bg);
  color: var(--ink);
  border-right: 1px solid var(--line);
  box-shadow: 20px 0 60px -20px rgba(0, 0, 0, 0.45);
}
.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 0 8px 8px;
}
.brand {
  display: flex;
  align-items: center;
  gap: 10px;
  color: var(--ink);
  text-decoration: none;
  font-family: var(--font-display);
  font-weight: var(--weight-strong);
  font-size: var(--t-xl, 1.35rem);
}
.search {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 46px;
  margin: 0 2px 10px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline, 1px solid var(--line));
  color: var(--ink-muted);
  font-size: var(--t-s);
  text-align: left;
}
.scroll {
  flex: 1;
  overflow-y: auto;
  overscroll-behavior: contain;
  margin: 0 -10px;
  padding: 0 10px 12px;
}
ul {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 2px;
}
.places {
  margin: 10px 0;
  padding: 10px 0;
  border-top: 1px solid var(--line);
  border-bottom: 1px solid var(--line);
}
.group {
  margin: 12px 0 4px 14px;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  text-transform: uppercase;
  letter-spacing: 0.06em;
  color: var(--ink-muted);
}
.item {
  display: flex;
  align-items: center;
  gap: 14px;
  width: 100%;
  min-height: 46px;
  padding: 0 14px;
  border-radius: var(--radius-m);
  color: var(--ink);
  text-decoration: none;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  text-align: left;
}
.item :deep(svg) {
  color: var(--ink-muted);
  flex: none;
}
.item:active {
  background: var(--surface-2);
}
@media (hover: hover) {
  .item:hover {
    background: var(--surface-2);
  }
}
.item[aria-current='page'] {
  background: var(--selection-soft);
  color: var(--selection);
}
.item[aria-current='page'] :deep(svg) {
  color: var(--selection);
}
.shared-note {
  margin: 14px 14px 0;
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.item.quiet {
  color: var(--ink-muted);
}
.foot {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 12px 14px 4px;
  border-top: 1px solid var(--line);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.server {
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
/*
 * An `elbow` frame (a theme's `nav.frame`, data-nav-frame on the root; NavRail.vue draws it on
 * wider screens): the menu button sits in a block of the nav color with a wide rounded corner
 * that turns into a bar along the bottom of the app bar, and the menu lists its pages as flat
 * blocks in the `nav.blocks` colors on the page background.
 */
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  [data-nav-frame='elbow'] .appbar {
    padding-left: 0;
    background: var(--bg);
    backdrop-filter: none;
    border-bottom: 0;
  }
  [data-nav-frame='elbow'] .appbar::before,
  [data-nav-frame='elbow'] .appbar::after {
    content: '';
    position: absolute;
    pointer-events: none;
  }
  [data-nav-frame='elbow'] .appbar::after {
    left: 0;
    right: 6px;
    bottom: 0;
    height: 8px;
    border-radius: 0 999px 999px 0;
    background: linear-gradient(90deg, var(--nav-bg) 0 calc(58% - 6px), transparent 0 58%, var(--nav-block-2) 0 calc(82% - 6px), transparent 0 82%, var(--nav-block-1) 0 calc(100% - 30px), transparent 0 calc(100% - 24px), var(--nav-block-6) 0);
  }
  [data-nav-frame='elbow'] .appbar::before {
    left: 56px;
    bottom: 8px;
    width: 12px;
    height: 12px;
    background: radial-gradient(circle at 100% 0, transparent 11.5px, var(--nav-bg) 12px);
  }
  [data-nav-frame='elbow'] .burger {
    align-self: stretch;
    width: 56px;
    height: auto;
    margin-top: 6px;
    margin-right: 14px;
    border-radius: 26px 0 0 0;
    background: var(--nav-bg);
    color: var(--nav-ink);
  }
  [data-nav-frame='elbow'] .burger:hover,
  [data-nav-frame='elbow'] .burger:active {
    background: var(--nav-bg);
    filter: brightness(1.12);
  }
}
[data-nav-frame='elbow'] .drawer {
  /* The menu itself is on the page; its items take the nav colors. */
  --ink: inherit;
  --ink-muted: inherit;
  --surface: inherit;
  --surface-2: inherit;
  --line: inherit;
  --selection: inherit;
  --selection-soft: inherit;
  --focus: inherit;
  background: var(--bg);
  border-right: 0;
}
[data-nav-frame='elbow'] .head {
  margin-bottom: 10px;
  padding: 10px 4px 8px 18px;
  border-radius: 30px 0 0 0;
  background: var(--nav-bg);
}
[data-nav-frame='elbow'] .head .brand,
[data-nav-frame='elbow'] .head .bar-btn {
  color: var(--nav-ink);
  text-transform: uppercase;
}
[data-nav-frame='elbow'] ul {
  gap: 4px;
}
[data-nav-frame='elbow'] .places {
  border: 0;
  padding: 0;
}
[data-nav-frame='elbow'] .item {
  min-height: 44px;
  border-radius: 0;
  color: var(--nav-ink);
  font-family: var(--font-display);
  font-weight: var(--display-weight);
  font-size: var(--t-m);
  letter-spacing: 0.04em;
  text-transform: uppercase;
}
[data-nav-frame='elbow'] .item :deep(svg) {
  color: var(--nav-ink);
}
[data-nav-frame='elbow'] li:nth-child(6n + 1) .item { background: var(--nav-block-1); }
[data-nav-frame='elbow'] li:nth-child(6n + 2) .item { background: var(--nav-block-2); }
[data-nav-frame='elbow'] li:nth-child(6n + 3) .item { background: var(--nav-block-3); }
[data-nav-frame='elbow'] li:nth-child(6n + 4) .item { background: var(--nav-block-4); }
[data-nav-frame='elbow'] li:nth-child(6n + 5) .item { background: var(--nav-block-5); }
[data-nav-frame='elbow'] li:nth-child(6n + 6) .item { background: var(--nav-block-6); }
[data-nav-frame='elbow'] li .item[aria-current='page'] {
  background: var(--nav-selection-soft);
  box-shadow: inset 6px 0 0 var(--nav-ink);
}
[data-nav-frame='elbow'] li .item.quiet {
  background: none;
  color: var(--ink-muted);
}
[data-nav-frame='elbow'] li .item.quiet :deep(svg) {
  color: var(--ink-muted);
}
@media (hover: hover) {
  [data-nav-frame='elbow'] .item:hover {
    filter: brightness(1.12);
  }
}
.menu-enter-active,
.menu-leave-active {
  transition: opacity 220ms var(--ease-out);
}
.menu-enter-active .drawer,
.menu-leave-active .drawer {
  transition: transform 280ms var(--ease-out);
}
.menu-enter-from,
.menu-leave-to {
  opacity: 0;
}
.menu-enter-from .drawer,
.menu-leave-to .drawer {
  transform: translateX(-100%);
}
@media (prefers-reduced-motion: reduce) {
  .menu-enter-active .drawer,
  .menu-leave-active .drawer {
    transition: none;
  }
}
</style>
