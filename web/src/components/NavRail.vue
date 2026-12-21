<script setup lang="ts">
import Icon from './Icon.vue'
import ApplySettings from './ApplySettings.vue'
import NewPip from './NewPip.vue'
import AttentionCount from './AttentionCount.vue'
import type { IconName } from './icons'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useUi } from '@/stores/ui'
import { usePluginPages } from '@/plugin-ui/pageList'
import { newsTray, newsAvailable, newUnder, unseen, notesCount, notesTitle } from '@/news'
import { locale, t, type Key } from '@/i18n'
import { useThemeStore } from '@/stores/theme'
import { usePersistentNotes } from '@/stores/persistentNotes'
import { useAttention } from '@/stores/attention'

const ui = useUi()
const pluginPages = usePluginPages()
const notes = usePersistentNotes()
const attention = useAttention()

const places: { to: string; label: Key; icon: IconName }[] = [
  { to: '/', label: 'nav.home', icon: 'home' },
  { to: '/energy', label: 'nav.energy', icon: 'leaf' },
  { to: '/history', label: 'nav.history', icon: 'chart' },
  { to: '/logbook', label: 'nav.logbook', icon: 'clock' },
  { to: '/entities', label: 'nav.entities', icon: 'list' },
  { to: '/automations', label: 'nav.automations', icon: 'bolt' },
  { to: '/scripts', label: 'nav.scripts', icon: 'code' },
  { to: '/scenes', label: 'nav.scenes', icon: 'sparkle' },
  { to: '/plugins', label: 'nav.plugins', icon: 'package' },
  { to: '/plugin-pages', label: 'plugin_ui.pages_short', icon: 'grid' },
]
// Plugin pages only once a plugin has one.
const links = computed(() => places.filter((l) => l.to !== '/plugin-pages' || pluginPages.pages.length > 0))
const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)

// Labels wrap between words only. A word too wide for the rail (a long one in a wide or
// monospaced theme font) shrinks to fit instead of breaking mid-word.
const rail = ref<HTMLElement>()
function fitLabels() {
  for (const el of rail.value?.querySelectorAll<HTMLElement>('.fit') ?? []) {
    el.style.fontSize = ''
    const over = el.scrollWidth / Math.max(1, el.clientWidth)
    if (over > 1.01) el.style.fontSize = `${Math.max(70, Math.floor(100 / over))}%`
  }
}
const refit = () => void nextTick(fitLabels)
const theme = useThemeStore()
watch(() => [theme.active, locale.value, links.value.length, notes.list.length], refit)
let observer: ResizeObserver | undefined
onMounted(() => {
  refit()
  document.fonts?.addEventListener('loadingdone', refit)
  if (typeof ResizeObserver !== 'undefined' && rail.value) {
    observer = new ResizeObserver(refit)
    observer.observe(rail.value)
  }
})
onBeforeUnmount(() => {
  document.fonts?.removeEventListener('loadingdone', refit)
  observer?.disconnect()
})
</script>

<template>
  <nav ref="rail" class="rail" :aria-label="t('nav.main')">
    <RouterLink to="/" class="mark" :aria-label="t('nav.runewatt_home')">
      <svg viewBox="0 0 32 32" width="36" height="36" aria-hidden="true">
        <rect x="8.5" y="4.8125" width="2.875" height="22.375" fill="currentColor" />
        <path d="M8.94 8.11 16.24 12.85 9.04 17.04 22.13 27 14.21 17.71 23.76 13.15 11.38 5z" fill="currentColor" stroke="currentColor" stroke-width=".375" stroke-linejoin="round" />
      </svg>
      <span v-if="theme.active.text?.brand" class="brand fit">{{ theme.active.text.brand }}</span>
    </RouterLink>
    <ul class="links">
      <li v-for="l in links" :key="l.to">
        <RouterLink :to="l.to" class="link" :active-class="l.to === '/' ? '' : 'active'" exact-active-class="active">
          <span class="link-icon"><Icon :name="l.icon" :size="22" /><span v-if="l.to !== '/'" class="link-pip" :class="{ left: attention.counts[l.to] }"><NewPip :ids="newUnder(l.to)" /></span><span v-if="attention.counts[l.to]" class="link-attn"><AttentionCount :count="attention.counts[l.to]!" :label="t('nav.attention', { count: attention.counts[l.to]! })" /></span></span>
          <span class="link-label fit">{{ t(l.label) }}</span>
        </RouterLink>
      </li>
    </ul>
    <div class="foot">
      <ApplySettings />
      <button v-if="notes.list.length" class="news-btn" type="button" data-testid="notes-open" :title="t('pn.count', { count: notes.list.length })" @click="notes.open = true">
        <span class="news-icon" aria-hidden="true"><Icon name="bell" :size="22" /><span class="news-count">{{ notes.list.length }}</span></span>
        <span class="fit">{{ t('pn.title') }}<NewPip id="notes-in-app" /></span>
        <!-- The name is the visible label, then the count ("Notifications (1)"). -->
        <span class="visually-hidden" data-testid="notes-count">{{ t('nav.count_paren', { count: notes.list.length }) }}</span>
      </button>
      <button v-if="unseen.length || newsAvailable" class="news-btn" type="button" data-testid="news-open" :title="unseen.length ? notesCount : notesTitle" @click="newsTray = true">
        <span class="news-icon" aria-hidden="true"><Icon name="sparkle" :size="22" /><span v-if="unseen.length" class="news-count">{{ unseen.length }}</span></span>
        <span class="fit">{{ notesTitle }}</span>
        <span v-if="unseen.length" class="visually-hidden" data-testid="news-count">{{ t('nav.count_paren', { count: unseen.length }) }}</span>
      </button>
      <button class="palette-btn" type="button" @click="ui.paletteOpen = true" :aria-keyshortcuts="isMac ? 'Meta+K' : 'Control+K'">
        <Icon name="search" :size="18" />
        <span class="kbd">{{ isMac ? '⌘K' : 'Ctrl K' }}</span>
        <span class="visually-hidden">{{ t('nav.quick_actions') }}</span>
      </button>
      <RouterLink to="/settings" class="link" active-class="active">
        <span class="link-icon"><Icon name="sliders" :size="22" /></span>
        <span class="link-label">{{ t('nav.settings') }}</span>
      </RouterLink>
    </div>
  </nav>
</template>

<style scoped>
.rail {
  position: sticky;
  top: 0;
  height: 100%;
  min-height: 0;
  /* A short window scrolls the rail: its links keep their width whether a scrollbar shows or not
     (a thin one, in room kept for it), and it never scrolls sideways. */
  overflow-x: hidden;
  overflow-y: auto;
  scrollbar-width: thin;
  scrollbar-gutter: stable;
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 22px 0 var(--nav-bottom-clearance);
  scroll-padding-bottom: var(--nav-bottom-clearance);
  gap: 22px;
  /* The rail's own colors (a theme's `nav`, themes/apply.ts navVars), the page's by default. */
  --ink: var(--nav-ink);
  --ink-muted: var(--nav-ink-muted);
  --surface-2: var(--nav-hover);
  --line: var(--nav-line);
  --selection: var(--nav-selection);
  --selection-soft: var(--nav-selection-soft);
  --focus: var(--nav-focus);
  color: var(--ink);
  border-right: 1px solid var(--line);
  background: var(--nav-bg);
  z-index: 20;
}
.mark {
  color: var(--ink);
  display: grid;
  place-items: center;
  gap: 4px;
  max-width: 100%;
  padding: 0 6px;
  text-decoration: none;
}
/* A theme's brand under the mark (theme `text.brand`), in the rail's ink. */
.brand {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: var(--t-xs);
  letter-spacing: var(--label-tracking, normal);
  line-height: 1.15;
  text-align: center;
}
.links {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 6px;
}
.link {
  display: grid;
  justify-items: center;
  gap: 4px;
  width: calc(var(--nav-w) - 12px);
  max-width: 100%;
  padding: 6px 0;
  color: var(--ink-muted);
  text-decoration: none;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  border-radius: var(--radius-m);
}
.link-label {
  max-width: 100%;
  text-align: center;
  line-height: 1.2;
}
.fit {
  min-width: 0;
  max-width: 100%;
  overflow-wrap: normal;
  hyphens: manual;
}
.link-icon {
  display: grid;
  place-items: center;
  width: 54px;
  height: 34px;
  border-radius: var(--radius-pill);
  transition:
    background-color 200ms,
    color 200ms,
    width 260ms var(--ease-spring);
}
.link:hover .link-icon {
  background: var(--surface-2);
  color: var(--ink);
}
.link-icon {
  position: relative;
}
.link-pip {
  position: absolute;
  top: -2px;
  right: 2px;
  display: flex;
}
/* With a count on the right, what's new moves to the left. */
.link-pip.left {
  right: auto;
  left: 2px;
}
.link-attn {
  position: absolute;
  top: -4px;
  right: -2px;
  display: flex;
  align-items: center;
}
.news-btn {
  display: grid;
  justify-items: center;
  gap: 4px;
  width: calc(var(--nav-w) - 12px);
  max-width: 100%;
  padding: 6px 2px;
  border-radius: var(--radius-m);
  color: var(--ink-muted);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  cursor: pointer;
}
.news-btn:hover {
  background: var(--surface-2);
  color: var(--ink);
}
.news-icon {
  position: relative;
  display: grid;
  place-items: center;
  width: 54px;
  height: 34px;
}
.news-count {
  position: absolute;
  top: 0;
  right: 0;
  min-width: 16px;
  padding: 1px 4px;
  border-radius: var(--radius-pill);
  background: var(--notice);
  color: var(--notice-ink);
  font-size: 10px;
  line-height: 14px;
}
.link.active {
  color: var(--ink);
}
.link.active .link-icon {
  background: var(--selection-soft);
  color: var(--selection);
  width: 60px;
}
.foot {
  margin-top: auto;
  display: grid;
  justify-items: center;
  gap: 14px;
}
.palette-btn {
  display: grid;
  justify-items: center;
  gap: 4px;
  color: var(--ink-muted);
  padding: 8px;
  border-radius: var(--radius-m);
}
.palette-btn:hover {
  color: var(--ink);
  background: var(--surface-2);
}
.kbd {
  font-size: 0.7rem;
  font-weight: var(--weight-strong);
  border: 1px solid var(--line);
  border-radius: 6px;
  padding: 1px 6px;
}
/*
 * An `elbow` frame (a theme's `nav.frame`, data-nav-frame on the root): flat blocks on the page
 * instead of a column. A cap in the nav color with a wide rounded corner (App.vue draws the bar
 * it turns into across the top), a block per link in the `nav.blocks` colors with its label in
 * caps at the bottom right, and the foot as a trunk that runs to the bottom and rounds off.
 */
[data-nav-frame='elbow'] .rail {
  /* Its blocks run to the page's edge. */
  scrollbar-gutter: auto;
  align-items: stretch;
  gap: 6px;
  padding: 12px 0 12px 12px;
  border-right: 0;
  background: transparent;
}
[data-nav-frame='elbow'] .mark {
  flex: none;
  display: flex;
  align-items: flex-end;
  justify-content: flex-start;
  height: 84px;
  padding: 0 0 10px 16px;
  border-radius: 64px 0 0 0;
  background: var(--nav-bg);
}
[data-nav-frame='elbow'] .links {
  gap: 6px;
}
[data-nav-frame='elbow'] .link {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 6px;
  width: auto;
  min-height: 46px;
  padding: 5px 10px 5px 14px;
  border-radius: 0;
  color: var(--ink);
  font-family: var(--font-display);
  font-size: var(--t-s);
  font-weight: var(--display-weight);
  letter-spacing: 0.04em;
  text-transform: uppercase;
}
[data-nav-frame='elbow'] .links li:nth-child(6n + 1) .link { background: var(--nav-block-1); }
[data-nav-frame='elbow'] .links li:nth-child(6n + 2) .link { background: var(--nav-block-2); }
[data-nav-frame='elbow'] .links li:nth-child(6n + 3) .link { background: var(--nav-block-3); }
[data-nav-frame='elbow'] .links li:nth-child(6n + 4) .link { background: var(--nav-block-4); }
[data-nav-frame='elbow'] .links li:nth-child(6n + 5) .link { background: var(--nav-block-5); }
[data-nav-frame='elbow'] .links li:nth-child(6n + 6) .link { background: var(--nav-block-6); }
[data-nav-frame='elbow'] .links .link.active,
[data-nav-frame='elbow'] .foot .link.active {
  background: var(--selection-soft);
  box-shadow: inset 6px 0 0 var(--selection);
}
[data-nav-frame='elbow'] .link-icon,
[data-nav-frame='elbow'] .link.active .link-icon,
[data-nav-frame='elbow'] .news-icon {
  align-self: flex-start;
  width: 24px;
  height: 24px;
  background: none;
  color: var(--ink);
}
[data-nav-frame='elbow'] .link.active .link-icon {
  color: var(--selection);
}
[data-nav-frame='elbow'] .link-label {
  text-align: right;
  line-height: 1.1;
}
[data-nav-frame='elbow'] .link:hover,
[data-nav-frame='elbow'] .news-btn:hover,
[data-nav-frame='elbow'] .palette-btn:hover {
  filter: brightness(1.12);
}
[data-nav-frame='elbow'] .link:hover .link-icon {
  background: none;
}
[data-nav-frame='elbow'] .link-pip {
  top: -4px;
  right: -8px;
}
[data-nav-frame='elbow'] .link-pip.left {
  left: -6px;
}
[data-nav-frame='elbow'] .link-attn {
  top: -4px;
  right: -14px;
}
[data-nav-frame='elbow'] .foot {
  flex: 1 0 auto;
  align-content: end;
  justify-items: stretch;
  gap: 4px;
  margin-top: 0;
  padding: 12px 0 40px;
  border-radius: 0 0 0 48px;
  background: var(--nav-bg);
}
[data-nav-frame='elbow'] .foot .link,
[data-nav-frame='elbow'] .news-btn,
[data-nav-frame='elbow'] .palette-btn {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  width: auto;
  min-height: 34px;
  padding: 4px 10px 4px 14px;
  border-radius: 0;
  background: none;
  color: var(--ink);
  font-family: var(--font-display);
  font-size: var(--t-xs);
  font-weight: var(--display-weight);
  letter-spacing: 0.04em;
  text-transform: uppercase;
  text-align: right;
}
[data-nav-frame='elbow'] .kbd {
  border-color: currentColor;
}
/* Phones use the app bar and its menu (PhoneNav.vue) instead. */
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .rail {
    display: none;
  }
}
</style>
