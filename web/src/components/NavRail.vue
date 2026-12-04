<script setup lang="ts">
import Icon from './Icon.vue'
import ApplySettings from './ApplySettings.vue'
import NewPip from './NewPip.vue'
import type { IconName } from './icons'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useConnectionStatus } from '@/composables/useConnectionStatus'
import { newsTray, newUnder, unseen, notesCount, notesTitle } from '@/news'
import { t, type Key } from '@/i18n'

const hass = useHass()
const ui = useUi()

const links: { to: string; label: Key; icon: IconName }[] = [
  { to: '/', label: 'nav.home', icon: 'home' },
  { to: '/energy', label: 'nav.energy', icon: 'leaf' },
  { to: '/entities', label: 'nav.entities', icon: 'list' },
  { to: '/automations', label: 'nav.automations', icon: 'bolt' },
  { to: '/scripts', label: 'nav.scripts', icon: 'code' },
  { to: '/scenes', label: 'nav.scenes', icon: 'sparkle' },
  { to: '/plugins', label: 'nav.plugins', icon: 'package' },
]

const { text: statusText } = useConnectionStatus()
const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)
</script>

<template>
  <nav class="rail" :aria-label="t('nav.main')">
    <RouterLink to="/" class="mark" :aria-label="t('nav.runewatt_home')">
      <svg viewBox="0 0 32 32" width="36" height="36" aria-hidden="true">
        <rect x="8.5" y="4.8125" width="2.875" height="22.375" fill="currentColor" />
        <path d="M8.94 8.11 16.24 12.85 9.04 17.04 22.13 27 14.21 17.71 23.76 13.15 11.38 5z" fill="currentColor" stroke="currentColor" stroke-width=".375" stroke-linejoin="round" />
      </svg>
    </RouterLink>
    <ul class="links">
      <li v-for="l in links" :key="l.to">
        <RouterLink :to="l.to" class="link" :active-class="l.to === '/' ? '' : 'active'" exact-active-class="active">
          <span class="link-icon"><Icon :name="l.icon" :size="22" /><span v-if="l.to !== '/'" class="link-pip"><NewPip :ids="newUnder(l.to)" /></span></span>
          <span class="link-label">{{ t(l.label) }}</span>
        </RouterLink>
      </li>
    </ul>
    <div class="foot">
      <ApplySettings />
      <button v-if="unseen.length" class="news-btn" type="button" data-testid="news-open" :aria-label="notesCount" :title="notesCount" @click="newsTray = true">
        <span class="news-icon" aria-hidden="true"><Icon name="sparkle" :size="22" /><span class="news-count">{{ unseen.length }}</span></span>
        <span>{{ notesTitle }}</span>
      </button>
      <button class="palette-btn" type="button" @click="ui.paletteOpen = true" :aria-keyshortcuts="isMac ? 'Meta+K' : 'Control+K'">
        <Icon name="search" :size="18" />
        <span class="kbd">{{ isMac ? '⌘K' : 'Ctrl K' }}</span>
        <span class="visually-hidden">{{ t('nav.quick_actions') }}</span>
      </button>
      <RouterLink to="/settings" class="status" active-class="active" :data-status="hass.status" :title="statusText">
        <span class="status-icon"><Icon name="sliders" :size="22" /><span class="status-dot" aria-hidden="true"></span></span>
        <strong>{{ t('nav.settings') }}</strong><span class="status-text">{{ statusText }}</span>
      </RouterLink>
    </div>
  </nav>
</template>

<style scoped>
.rail {
  position: sticky;
  top: 0;
  height: 100dvh;
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 22px 0 18px;
  gap: 22px;
  border-right: 1px solid var(--line);
  background: color-mix(in oklab, var(--bg) 70%, var(--surface));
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
  width: 76px;
  padding: 6px 0;
  color: var(--ink-muted);
  text-decoration: none;
  font-size: var(--t-xs);
  font-weight: 700;
  border-radius: var(--radius-m);
}
.link-icon {
  display: grid;
  place-items: center;
  width: 54px;
  height: 34px;
  border-radius: 99px;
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
.news-btn {
  display: grid;
  justify-items: center;
  gap: 4px;
  width: 76px;
  max-width: 100%;
  padding: 6px 2px;
  border-radius: var(--radius-m);
  color: var(--ink-muted);
  overflow-wrap: anywhere;
  font-size: var(--t-xs);
  font-weight: 700;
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
  border-radius: 99px;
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
  font-weight: 700;
  border: 1px solid var(--line);
  border-radius: 6px;
  padding: 1px 6px;
}
.status {
  display: grid;
  justify-items: center;
  gap: 4px;
  font-size: 0.7rem;
  color: var(--ink-muted);
  text-align: center;
  max-width: 80px;
  text-decoration: none;
  padding: 8px;
  border-radius: var(--radius-m);
}
.status:hover { background: var(--surface-2); color: var(--ink); }
.status strong { font-size: var(--t-xs); }
.status-icon { position: relative; display: grid; place-items: center; width: 48px; height: 30px; }
.status.active .status-icon { color: var(--selection); background: var(--selection-soft); border-radius: 99px; }
.status-dot {
  position: absolute; right: 3px; bottom: 2px;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--ink-faint);
}
.status[data-status='connected'] .status strong { font-size: var(--t-xs); }
.status-icon { position: relative; display: grid; place-items: center; width: 48px; height: 30px; }
.status.active .status-icon { color: var(--selection); background: var(--selection-soft); border-radius: 99px; }
.status-dot {
  position: absolute; right: 3px; bottom: 2px;
  background: var(--on);
  box-shadow: 0 0 0 3px var(--on-soft);
}
.status[data-status='reconnecting'] .status-dot,
.status[data-status='connecting'] .status strong { font-size: var(--t-xs); }
.status-icon { position: relative; display: grid; place-items: center; width: 48px; height: 30px; }
.status.active .status-icon { color: var(--selection); background: var(--selection-soft); border-radius: 99px; }
.status-dot {
  position: absolute; right: 3px; bottom: 2px;
  background: var(--warn);
  animation: blink 1s infinite alternate;
}
@keyframes blink {
  to { opacity: 0.3; }
}

/* Phones use the app bar and its menu (PhoneNav.vue) instead. */
@media (max-width: 760px) {
  .rail {
    display: none;
  }
}
</style>
