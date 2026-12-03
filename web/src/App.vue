<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useIconSets } from '@/stores/iconSets'
import { useHass } from '@/stores/hass'
import { useRoute } from 'vue-router'
import { t } from '@/i18n'
import { useThemeStore } from '@/stores/theme'
import { useUi } from '@/stores/ui'
import NavRail from '@/components/NavRail.vue'
import PhoneNav from '@/components/PhoneNav.vue'
import ToastHost from '@/components/ToastHost.vue'
import CommandPalette from '@/components/CommandPalette.vue'
import EntityDrawer from '@/components/EntityDrawer.vue'
import ConnectionBanner from '@/components/ConnectionBanner.vue'
import DemoStrip from '@/components/DemoStrip.vue'
import LocationNudge from '@/components/LocationNudge.vue'
import NewsTray from '@/components/NewsTray.vue'
import OfflinePage from '@/components/OfflinePage.vue'
import LoginView from '@/views/LoginView.vue'
import SetupView from '@/views/SetupView.vue'
import { useAccounts } from '@/stores/accounts'
import PinSheet from '@/share/PinSheet.vue'
import ShareGone from '@/share/ShareGone.vue'
import { takePendingShare } from '@/share/link'
import { demoAllowed, demoSite } from '@/utils/demoSite'
import { watchNews } from '@/news'
import { askedForExternalAuth, inExternalApp } from '@/ha/externalAuth'

useIconSets()
const hass = useHass()
const route = useRoute()
const settingsPage = computed(() => route.path === '/settings' || route.path.startsWith('/settings/'))
const accounts = useAccounts()
const checkingSetup = ref(false)
let setupCheck = 0
watch(() => hass.ready && hass.mode === 'live' ? hass.conn : null, async (conn) => {
  const check = ++setupCheck
  checkingSetup.value = !!conn
  accounts.me = null
  accounts.list = []
  accounts.canManage = null
  if (!conn) return
  try {
    await accounts.refresh()
  } catch {
    // Older/Home Assistant servers may not support account management.
  } finally {
    if (check === setupCheck) checkingSetup.value = false
  }
}, { immediate: true })
useThemeStore() // applies the active theme immediately
const ui = useUi()
watchNews()
const booting = ref(true)
// A share link (/share#k=…): just the shared dashboards, no sign-in. A link to one dashboard
// shows no navigation; a link to several gets a menu of only those.
const isShare = typeof location !== 'undefined' && /^\/share(\/|$)/.test(location.pathname)
const shareNav = computed(() => (hass.share?.dashboards.length ?? 0) > 1)

async function openShare() {
  const link = takePendingShare()
  if (link) await hass.connectShare(link.server ?? location.origin, link.token)
  else await hass.resumeShare()
}

// The demo site always opens the demo house; a development build does with ?demo in the URL.
// The app people install has no demo house.
onMounted(async () => {
  const params = new URLSearchParams(location.search)
  if (isShare) await openShare()
  else if ((params.has('demo') && demoAllowed) || demoSite) await hass.connectDemo().catch(() => {})
  // Inside Home Assistant's phone app, which signs this page in with its own session.
  else if (askedForExternalAuth() || inExternalApp()) await hass.connectExternal().catch(() => hass.resume({ demo: demoAllowed }))
  else await hass.resume({ demo: demoAllowed })
  booting.value = false
  window.addEventListener('keydown', onKey)
})
onBeforeUnmount(() => window.removeEventListener('keydown', onKey))

function onKey(e: KeyboardEvent) {
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault()
    if (hass.ready && hass.mode !== 'share') ui.paletteOpen = !ui.paletteOpen
  }
}
</script>

<template>
  <div v-if="booting || checkingSetup" class="boot" aria-busy="true" :aria-label="t('app.loading')">
    <svg viewBox="0 0 32 32" width="56" height="56" aria-hidden="true">
      <rect x="8.5" y="4.8125" width="2.875" height="22.375" fill="currentColor" />
      <path d="M8.94 8.11 16.24 12.85 9.04 17.04 22.13 27 14.21 17.71 23.76 13.15 11.38 5z" fill="currentColor" stroke="currentColor" stroke-width=".375" stroke-linejoin="round" />
    </svg>
  </div>
  <template v-else-if="isShare">
    <div v-if="hass.mode === 'share'" class="shell share" :class="{ 'with-nav': shareNav }">
      <PhoneNav v-if="shareNav" />
      <main id="main" class="main" tabindex="-1">
        <ConnectionBanner />
        <RouterView />
      </main>
      <EntityDrawer />
      <PinSheet />
    </div>
    <ShareGone v-else :message="hass.shareError" @retry="openShare" />
  </template>
  <LoginView v-else-if="!hass.mode" />
  <SetupView v-else-if="hass.mode === 'live' && accounts.needsSetup" />
  <div v-else class="shell" :class="{ 'settings-shell': settingsPage && !hass.offline }">
    <a class="skip" href="#main">{{ t('app.skip') }}</a>
    <NavRail />
    <PhoneNav />
    <main id="main" class="main" tabindex="-1">
      <ConnectionBanner />
      <LocationNudge />
      <RouterView v-slot="{ Component, route }">
        <Transition name="page" mode="out-in">
          <!-- Offline, only pages that work from the last-known state open; the rest say they need the connection. -->
          <component :is="hass.offline && !route.meta.offline ? OfflinePage : Component" />
        </Transition>
      </RouterView>
    </main>
    <DemoStrip />
    <EntityDrawer />
    <CommandPalette />
    <NewsTray />
  </div>
  <ToastHost />
</template>

<style scoped>
.boot {
  min-height: 100dvh;
  display: grid;
  place-items: center;
  color: var(--ink-muted);
}
.boot svg {
  animation: boot-pulse 1.4s ease-in-out infinite alternate;
}
@keyframes boot-pulse {
  from { opacity: 0.35; }
  to { opacity: 1; }
}
.shell {
  min-height: 100dvh;
  display: grid;
  grid-template-columns: var(--nav-w) 1fr;
}
.shell.share {
  grid-template-columns: 1fr;
  align-content: start;
}
@media (min-width: 861px) {
  .settings-shell {
    height: 100dvh;
    min-height: 0;
    overflow: hidden;
    grid-template-columns: var(--nav-w) minmax(0, 1fr);
  }
  .settings-shell > .main {
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
    padding: 0;
  }
  .settings-shell > .main > :not(.settings) {
    flex-shrink: 0;
  }
}
.main {
  min-width: 0;
  padding: clamp(20px, 4vw, 48px) clamp(16px, 4vw, 56px) 96px;
  outline: none;
}
.skip {
  position: fixed;
  left: 12px;
  top: -60px;
  z-index: 100;
  background: var(--accent);
  color: var(--accent-ink);
  padding: 10px 16px;
  border-radius: var(--radius-s);
  font-weight: 700;
}
.skip:focus {
  top: 12px;
}
.page-enter-active,
.page-leave-active {
  transition:
    opacity 180ms var(--ease-out),
    transform 220ms var(--ease-out);
}
.page-enter-from {
  opacity: 0;
  transform: translateY(6px);
}
.page-leave-to {
  opacity: 0;
}
@media (max-width: 760px) {
  .shell {
    grid-template-columns: 1fr;
  }
  .main {
    padding-top: 12px;
    padding-bottom: calc(56px + env(safe-area-inset-bottom));
  }
  .share:not(.with-nav) .main {
    padding-top: calc(16px + env(safe-area-inset-top));
    padding-bottom: calc(24px + env(safe-area-inset-bottom));
  }
}
</style>
