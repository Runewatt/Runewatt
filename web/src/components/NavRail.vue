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
  overflow-y: auto;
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
/* Phones use the app bar and its menu (PhoneNav.vue) instead. */
@media (max-width: 760px) {
  .rail {
    display: none;
  }
}
</style>
