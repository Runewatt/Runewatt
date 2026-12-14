<script setup lang="ts">
// The breadcrumb bar a dashboard theme can ask for (`bar: breadcrumb`): the home's name and this
// dashboard's (a menu of the others), then the connection, today's date and a button that mutes
// whatever is playing. Tabs stay the default bar.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { useNow } from '@/composables/useNow'
import { muteTargets } from './homeCards'
import { vRoving } from '@/composables/roving'
import { vBusy } from '@/composables/busy'
import { locale, t } from '@/i18n'

const props = defineProps<{ tabs: { dashboard_id: string; title: string; to: string }[]; current: string; title: string; canAdd: boolean }>()
const emit = defineEmits<{ add: [] }>()
const hass = useHass()
const now = useNow(60_000)

const home = computed(() => hass.config?.location_name || t('nav.home'))
const homeTo = computed(() => props.tabs.find((d) => d.dashboard_id === 'home')?.to ?? '/')
const date = computed(() => new Date(now.value).toLocaleDateString(locale.value, { month: 'short', day: 'numeric' }))
const link = computed(() => {
  if (hass.mode === 'demo') return { icon: 'wifi', text: t('bar.demo') }
  if (hass.mode === 'share') return { icon: 'link', text: t('bar.shared') }
  if (hass.offline) return { icon: 'cloud', text: t('bar.offline') }
  if (hass.status === 'reconnecting' || hass.status === 'connecting') return { icon: 'restart', text: t('bar.reconnecting') }
  return { icon: 'wifi', text: t('bar.connected') }
})

// ---- mute what's playing ----
const mute = computed(() => muteTargets(hass.entities))
const muting = ref(false)
// One name whether or not it's pressed (aria-pressed says which), so a screen reader hears a toggle.
const muteLabel = computed(() => (mute.value.ids.length ? t('bar.mute', { count: mute.value.ids.length }) : t('bar.nothing_playing')))
async function toggleMute() {
  const { ids, muted } = mute.value
  if (!ids.length || muting.value) return
  muting.value = true
  try {
    await hass.callService('media_player', 'volume_mute', { is_volume_muted: !muted }, { entity_id: ids })
  } catch {
    /* the store shows a toast */
  } finally {
    muting.value = false
  }
}

// ---- the other dashboards, in a menu on this one's name ----
const open = ref(false)
const wrap = ref<HTMLElement | null>(null)
const button = ref<HTMLButtonElement | null>(null)
const others = computed(() => props.tabs.length > 1 || props.canAdd)
function away(e: PointerEvent) {
  if (wrap.value && !wrap.value.contains(e.target as Node)) open.value = false
}
watch(open, (o) => (o ? document.addEventListener('pointerdown', away, true) : document.removeEventListener('pointerdown', away, true)))
onBeforeUnmount(() => document.removeEventListener('pointerdown', away, true))
function close() {
  open.value = false
  button.value?.focus()
}
function focusOut(e: FocusEvent) {
  if (open.value && wrap.value && !wrap.value.contains(e.relatedTarget as Node | null)) open.value = false
}
</script>

<template>
  <div class="crumbs">
    <RouterLink :to="homeTo" class="home"><Icon name="home" :size="20" /><span>{{ home }}</span></RouterLink>
    <span class="sep" aria-hidden="true">/</span>
    <div v-if="others" ref="wrap" class="here" @focusout="focusOut">
      <button ref="button" type="button" class="cur" aria-haspopup="menu" :aria-expanded="open" :aria-label="t('bar.switch', { name: title })" @click="open = !open">
        <span>{{ title }}</span><Icon name="down" :size="16" />
      </button>
      <div v-if="open" class="menu" role="menu" v-roving @keydown.esc="close">
        <RouterLink v-for="d in tabs" :key="d.dashboard_id" :to="d.to" role="menuitem" :aria-current="d.dashboard_id === current ? 'page' : undefined" @click="open = false">
          <Icon v-if="d.dashboard_id === current" name="check" :size="16" /><span v-else class="gap" aria-hidden="true"></span>{{ d.title }}
        </RouterLink>
        <button v-if="canAdd" role="menuitem" type="button" @click="(open = false), emit('add')"><Icon name="plus" :size="16" /> {{ t('nav.new_dashboard') }}</button>
      </div>
    </div>
    <span v-else class="cur" aria-current="page">{{ title }}</span>
  </div>
  <div class="status">
    <span class="link" role="status"><Icon :name="link.icon" :size="18" /> {{ link.text }}</span>
    <time class="date" :datetime="new Date(now).toISOString().slice(0, 10)">{{ date }}</time>
    <button
      type="button"
      class="mute"
      :disabled="!mute.ids.length"
      v-busy="muting"
      :aria-pressed="mute.muted"
      :aria-label="muteLabel"
      :title="mute.muted ? t('bar.unmute', { count: mute.ids.length }) : muteLabel"
      @click="toggleMute"
    >
      <Icon :name="mute.muted ? 'mute' : 'volume'" :size="20" />
    </button>
  </div>
</template>

<style scoped>
.crumbs {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
  font-size: var(--t-m);
}
.home {
  display: inline-flex;
  align-items: center;
  gap: 12px;
  color: var(--ink-muted);
  text-decoration: none;
  white-space: nowrap;
}
.home:hover {
  color: var(--ink);
}
.sep {
  color: var(--ink-muted);
}
.here {
  position: relative;
}
.cur {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 36px;
  color: var(--ink);
  font-weight: var(--weight-strong);
  white-space: nowrap;
}
.menu {
  position: absolute;
  inset-inline-start: 0;
  top: calc(100% + 6px);
  z-index: 30;
  display: grid;
  min-width: 220px;
  padding: 6px;
  border-radius: var(--radius-m);
  background: var(--surface);
  box-shadow: var(--elev-2);
  border: 1px solid var(--line);
}
.menu a,
.menu button {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 12px;
  border-radius: 8px;
  color: var(--ink);
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  text-decoration: none;
  text-align: start;
}
.menu a:hover,
.menu button:hover {
  background: var(--surface-2);
}
.gap {
  width: 16px;
}
.status {
  display: flex;
  align-items: center;
  gap: 28px;
  margin-inline-start: auto;
  color: var(--ink-muted);
  font-size: var(--t-m);
}
.link {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  white-space: nowrap;
}
.date {
  white-space: nowrap;
}
.mute {
  display: grid;
  place-items: center;
  width: 54px;
  height: 54px;
  border-radius: var(--radius-m);
  background: var(--surface);
  border: 1px solid var(--line);
  color: var(--ink);
  box-shadow: var(--elev-1);
}
.mute:hover:not(:disabled) {
  background: color-mix(in oklab, var(--accent) 8%, var(--surface));
}
.mute[aria-pressed='true'] {
  background: color-mix(in oklab, var(--on) 14%, var(--surface));
}
.mute:disabled {
  color: var(--ink-muted);
  box-shadow: none;
}
@media (max-width: 1000px) {
  .link {
    display: none;
  }
}
</style>
