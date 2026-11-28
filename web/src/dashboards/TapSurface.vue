<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue'
import { useRouter } from 'vue-router'
import type { Card, CardAction, TapAction } from './types'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { domainOf } from '@/utils/entity'
import { defaultTap } from './model'
import ConfirmActionSheet from './ConfirmActionSheet.vue'

// Wraps a card that takes tap_action / hold_action. Hold is a 500 ms press (or the context-menu
// key / Shift+Enter on a keyboard). Service calls confirm first when the action says so; the
// confirmation is drawn in the app theme.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const router = useRouter()
const toasts = useToasts()
const pending = ref<CardAction | null>(null)

const tap = computed<TapAction>(() => props.card.tap_action ?? defaultTap(props.card))
const hold = computed<TapAction | null>(() => props.card.hold_action ?? null)
const active = computed(() => tap.value.action !== 'none' || !!hold.value)

function describe(t: TapAction): string {
  switch (t.action) {
    case 'toggle':
      return 'toggle'
    case 'more-info':
      return 'show details'
    case 'navigate':
      return `open ${t.dashboard}`
    case 'call':
      return t.call.label
    default:
      return ''
  }
}
const label = computed(() => {
  const parts = [describe(tap.value)]
  if (hold.value) parts.push(`hold to ${describe(hold.value)}`)
  return parts.filter(Boolean).join(', ')
})

async function call(a: CardAction) {
  const [domain, service] = a.service.split('.') as [string, string]
  try {
    await hass.callService(domain, service, a.data, { entity_id: a.target.entity_id })
    toasts.push(`${a.label}: done`, 'success')
  } catch {
    /* toast shown by the store */
  }
}

function run(t: TapAction) {
  const c = props.card
  switch (t.action) {
    case 'more-info': {
      const id = t.entity ?? c.entity
      if (id) ui.openEntity(id)
      break
    }
    case 'toggle': {
      const id = c.entity
      if (!id) break
      const d = domainOf(id)
      const on = hass.entities[id]?.state === 'on'
      if (d === 'scene' || d === 'script') hass.callService(d, 'turn_on', undefined, { entity_id: id }).catch(() => {})
      else hass.callService(d, 'toggle', undefined, { entity_id: id }, { optimistic: { entity_id: id, state: on ? 'off' : 'on' } }).catch(() => {})
      break
    }
    case 'navigate':
      // A share link opens one dashboard only.
      if (hass.mode === 'share') break
      void router.push(t.dashboard === 'home' ? '/' : `/d/${t.dashboard}`)
      break
    case 'call':
      if (t.call.confirm) pending.value = t.call
      else void call(t.call)
      break
  }
}

let timer: ReturnType<typeof setTimeout> | null = null
let held = false
function clear() {
  if (timer) clearTimeout(timer)
  timer = null
}
function down(ev: PointerEvent) {
  if (ev.button !== 0) return
  held = false
  clear()
  if (hold.value)
    timer = setTimeout(() => {
      held = true
      timer = null
      run(hold.value!)
    }, 500)
}
function up() {
  clear()
}
function click() {
  if (held) {
    held = false
    return
  }
  run(tap.value)
}
function key(ev: KeyboardEvent) {
  if (ev.key !== 'Enter' && ev.key !== ' ') return
  ev.preventDefault()
  if (ev.shiftKey && hold.value) run(hold.value)
  else run(tap.value)
}
function menu(ev: Event) {
  if (!hold.value) return
  ev.preventDefault()
  if (!held) run(hold.value)
  held = false
}
onBeforeUnmount(clear)
</script>

<template>
  <div
    v-if="active"
    class="tap"
    role="button"
    tabindex="0"
    :aria-label="label ? `${card.title || card.entity || card.type}: ${label}` : undefined"
    @pointerdown="down"
    @pointerup="up"
    @pointerleave="up"
    @pointercancel="up"
    @click="click"
    @keydown="key"
    @contextmenu="menu"
  >
    <slot />
    <ConfirmActionSheet :action="pending" @close="pending = null" @confirm="(a) => ((pending = null), call(a))" />
  </div>
  <slot v-else />
</template>

<style scoped>
.tap {
  display: flex;
  cursor: pointer;
  border-radius: var(--radius-m);
  -webkit-touch-callout: none;
  user-select: none;
  transition: transform calc(160ms * var(--motion-k, 1)) var(--ease-spring);
}
.tap > :deep(*) {
  flex: 1;
  min-width: 0;
}
.tap:active {
  transform: scale(0.985);
}
.tap:focus-visible {
  outline: 2px solid var(--focus, var(--accent));
  outline-offset: 2px;
}
</style>
