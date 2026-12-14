<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, onUpdated, ref, useId } from 'vue'
import { useRouter } from 'vue-router'
import type { Card, CardAction, TapAction } from './types'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { domainOf } from '@/utils/entity'
import { cardTitle, defaultTap } from './model'
import { useDashboards } from './store'
import { t as tr } from '@/i18n'
import ConfirmActionSheet from './ConfirmActionSheet.vue'
import { useBusy } from '@/composables/busy'

// Wraps a card that takes tap_action / hold_action. Hold is a 500 ms press (or the context-menu
// key / Shift+Enter on a keyboard). Service calls confirm first when the action says so; the
// confirmation is drawn in the app theme.
//
// For screen readers the card itself is the button, named by what it shows (its name and value),
// with what a tap and a hold do as its description. A card with controls of its own (an image
// card's badges) can't be one button: it gets a separate button, named by the card, for the
// keyboard and screen readers.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const router = useRouter()
const toasts = useToasts()
const pending = ref<CardAction | null>(null)

const tap = computed<TapAction>(() => props.card.tap_action ?? defaultTap(props.card))
const hold = computed<TapAction | null>(() => props.card.hold_action ?? null)
const active = computed(() => tap.value.action !== 'none' || !!hold.value)

const dashboards = useDashboards()
function describe(t: TapAction): string {
  switch (t.action) {
    case 'toggle':
      return tr('tap.toggle')
    case 'more-info':
      return tr('tap.details')
    case 'navigate': {
      const title = t.dashboard === 'home' ? tr('nav.home') : dashboards.list.find((d) => d.dashboard_id === t.dashboard)?.title
      return title ? tr('tap.open', { dashboard: title }) : tr('tap.open_other')
    }
    case 'call':
      return t.call.label
    default:
      return ''
  }
}
/** What a tap and a hold do, read after the card's name. */
const hint = computed(() => {
  const parts = [describe(tap.value)]
  if (hold.value) parts.push(tr('tap.hold', { action: describe(hold.value) }))
  return parts.filter(Boolean).join('. ')
})
const hintId = useId()
const name = computed(() => {
  const c = props.card
  const e = c.entity ? hass.entities[c.entity] : undefined
  return c.title || (e?.attributes.friendly_name as string | undefined) || c.entity || cardTitle(c.type)
})
/** A toggle tap on something that's on or off says which, as a toggle button does. */
const pressed = computed(() => {
  const id = props.card.entity
  if (tap.value.action !== 'toggle' || !id) return undefined
  const state = hass.entities[id]?.state
  return state === 'on' ? 'true' : state === 'off' ? 'false' : undefined
})
const root = ref<HTMLElement | null>(null)
/** The card has focusable controls of its own, which a button can't hold. */
const nested = ref(false)
function look() {
  const el = root.value
  nested.value = !!el?.querySelector(':scope > :not(.hit) :is(button, a[href], input, select, textarea, [tabindex])')
}
onMounted(look)
onUpdated(look)

// A call on its way: the card shows a spinner in its corner and ignores more taps that would call it again. The
// card's own entity counts too (a scene or script run, or a command from anywhere else, until the server answers).
const calling = useBusy()
const waiting = computed(() => calling.any.value || (!!props.card.entity && hass.pending(props.card.entity)))
function call(a: CardAction) {
  const [domain, service] = a.service.split('.') as [string, string]
  return calling.run(async () => {
    try {
      await hass.callService(domain, service, a.data, { entity_id: a.target.entity_id })
      toasts.push(tr('tap.done', { action: a.label }), 'success')
    } catch {
      /* toast shown by the store */
    }
  })
}
/** A confirmed call keeps its sheet up, its button working, until the server answers. */
async function confirmed(a: CardAction) {
  await call(a)
  if (pending.value === a) pending.value = null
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
      if (d === 'scene' || d === 'script') {
        if (!hass.pending(id)) hass.callService(d, 'turn_on', undefined, { entity_id: id }).catch(() => {})
      }
      else hass.callService(d, 'toggle', undefined, { entity_id: id }, { optimistic: { entity_id: id, state: on ? 'off' : 'on' } }).catch(() => {})
      break
    }
    case 'navigate':
      // A share link opens one dashboard only.
      if (hass.mode === 'share') break
      void router.push(t.dashboard === 'home' ? '/' : `/d/${t.dashboard}`)
      break
    case 'call':
      if (calling.any.value) break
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
    ref="root"
    class="tap"
    :role="nested ? undefined : 'button'"
    :tabindex="nested ? undefined : 0"
    :aria-describedby="nested ? undefined : hintId"
    :aria-pressed="nested ? undefined : pressed"
    :aria-busy="waiting || undefined"
    @pointerdown="down"
    @pointerup="up"
    @pointerleave="up"
    @pointercancel="up"
    @click="click"
    @keydown="nested ? undefined : key($event)"
    @contextmenu="menu"
  >
    <slot />
    <button
      v-if="nested"
      class="hit"
      type="button"
      :aria-label="name"
      :aria-describedby="hintId"
      :aria-pressed="pressed"
      @click.stop="click"
      @keydown="key"
    ></button>
    <span :id="hintId" class="visually-hidden" aria-hidden="true">{{ hint }}</span>
    <span class="busy-spinner tap-busy" :class="{ on: waiting }" aria-hidden="true"></span>
    <ConfirmActionSheet :action="pending" :busy="calling.any.value" @close="pending = null" @confirm="confirmed" />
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
.tap:focus-visible,
.tap:has(> .hit:focus-visible) {
  /* The app theme's ring style (themes/apply.ts), as on every other control. */
  outline: max(2px, var(--focus-w, 2px)) var(--focus-style, solid) var(--focus, var(--accent));
  outline-offset: 2px;
}
.tap {
  position: relative;
}
/* For the keyboard and screen readers only: a pointer reaches the card, and its controls, as before. */
.hit {
  position: absolute;
  inset: 0;
  pointer-events: none;
  border: 0;
  padding: 0;
  margin: 0;
  background: none;
  cursor: pointer;
  border-radius: inherit;
}
.hit:focus-visible {
  outline: none;
}
.tap > .visually-hidden {
  flex: none;
}
/* Over the card's corner, out of the flow, so the card keeps its layout while a call is on its way. */
.tap > .tap-busy {
  position: absolute;
  top: 10px;
  right: 10px;
  flex: none;
  min-width: 0;
  font-size: 16px;
  pointer-events: none;
}
</style>
