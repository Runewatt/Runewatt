<script setup lang="ts">
import Icon from './Icon.vue'
import type { IconName } from './icons'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useConnectionStatus } from '@/composables/useConnectionStatus'

const hass = useHass()
const ui = useUi()

const links: { to: string; label: string; icon: IconName }[] = [
  { to: '/', label: 'Home', icon: 'home' },
  { to: '/entities', label: 'Entities', icon: 'list' },
  { to: '/automations', label: 'Automations', icon: 'bolt' },
  { to: '/plugins', label: 'Plugins', icon: 'package' },
  { to: '/settings', label: 'Settings', icon: 'sliders' },
]

const { text: statusText } = useConnectionStatus()
const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)
</script>

<template>
  <nav class="rail" aria-label="Main">
    <RouterLink to="/" class="mark" aria-label="Runewatt home">
      <svg viewBox="0 0 32 32" width="36" height="36" aria-hidden="true">
        <rect x="9.125" y="5.875" width="3.375" height="20" rx=".75" fill="currentColor" />
        <path d="M12.375 5.875h4.125l5.25 8.25h-4.375l5.375 12-9.875-10.125h4.375l-4.875-6.75z" class="ember" stroke-width=".5" stroke-linejoin="round" />
      </svg>
    </RouterLink>
    <ul class="links">
      <li v-for="l in links" :key="l.to">
        <RouterLink :to="l.to" class="link" :active-class="l.to === '/' ? '' : 'active'" exact-active-class="active">
          <span class="link-icon"><Icon :name="l.icon" :size="22" /></span>
          <span class="link-label">{{ l.label }}</span>
        </RouterLink>
      </li>
    </ul>
    <div class="foot">
      <button class="palette-btn" type="button" @click="ui.paletteOpen = true" :aria-keyshortcuts="isMac ? 'Meta+K' : 'Control+K'">
        <Icon name="search" :size="18" />
        <span class="kbd">{{ isMac ? '⌘K' : 'Ctrl K' }}</span>
        <span class="visually-hidden">Open quick actions</span>
      </button>
      <div class="status" :data-status="hass.status" role="status">
        <span class="status-dot" aria-hidden="true"></span>
        <span class="status-text">{{ statusText }}</span>
      </div>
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
.ember {
  fill: var(--glow);
  filter: drop-shadow(0 0 5px var(--glow));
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
.link.active {
  color: var(--ink);
}
.link.active .link-icon {
  background: var(--accent-soft);
  color: var(--accent);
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
}
.status-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--ink-faint);
}
.status[data-status='connected'] .status-dot {
  background: var(--on);
  box-shadow: 0 0 0 3px var(--on-soft);
}
.status[data-status='reconnecting'] .status-dot,
.status[data-status='connecting'] .status-dot {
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
