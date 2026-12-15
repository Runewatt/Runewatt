<script setup lang="ts">
import { ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { ICONS, type IconName } from '@/components/icons'
import type { Card, CardAction } from '../types'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import ConfirmActionSheet from '../ConfirmActionSheet.vue'
import { isSensitiveAction } from '../model'
import { useActionLayout } from '../actionLayout'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ card: Card }>()
// Small chips in a row, or big tiles (icon, title, subtitle) in a grid: the card's choice, else the theme's.
const layout = useActionLayout(() => props.card)
const hass = useHass()
const toasts = useToasts()
const pending = ref<CardAction | null>(null)
let pendingIndex = -1
// Each button shows its call on its way, and a press on it meanwhile does nothing.
const busy = useBusy()
const iconOf = (a: CardAction): IconName => (a.icon && (a.icon in ICONS || a.icon.includes(':')) ? (a.icon as IconName) : 'sparkle')

// The server refuses to save a sensitive action without `confirm`, but don't rely on the stored
// flag alone: ask again here for anything that unlocks, opens or disarms.
const asks = (a: CardAction) => a.confirm || isSensitiveAction(a.service, a.target.entity_id)

async function run(a: CardAction, i: number) {
  if (busy.is(i)) return
  if (asks(a)) {
    pending.value = a
    pendingIndex = i
    return
  }
  await call(a, i)
}
function call(a: CardAction, i: number) {
  const [domain, service] = a.service.split('.') as [string, string]
  return busy.run(i, async () => {
    try {
      await hass.callService(domain, service, a.data, { entity_id: a.target.entity_id })
      toasts.push(t('al.done', { action: a.label }), 'success')
    } catch {
      /* toast shown by the store */
    }
  })
}
/** A confirmed call keeps its sheet up, its button working, until the server answers. */
async function confirmed(a: CardAction) {
  await call(a, pendingIndex)
  if (pending.value === a) pending.value = null
}
</script>

<template>
  <div class="dcard buttons" :class="[layout, { untitled: !card.title }]">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <div v-if="layout === 'tiles'" class="grid">
      <button v-for="(a, i) in card.actions ?? []" :key="i" class="big" v-busy="busy.is(i)" type="button" @click="run(a, i)">
        <span class="sym"><Icon :name="iconOf(a)" :size="20" /></span>
        <span class="words">
          <strong>{{ a.label }}</strong>
          <small v-if="a.subtitle">{{ a.subtitle }}</small>
        </span>
        <Icon v-if="asks(a)" name="shield" :size="14" class="conf corner" :label="t('dt.asks_confirm')" />
      </button>
    </div>
    <div v-else class="row">
      <button v-for="(a, i) in card.actions ?? []" :key="i" class="act" v-busy="busy.is(i)" type="button" @click="run(a, i)">
        <Icon :name="iconOf(a)" :size="18" />
        <span>{{ a.label }}</span>
        <Icon v-if="asks(a)" name="shield" :size="14" class="conf" :label="t('dt.asks_confirm')" />
      </button>
    </div>
    <ConfirmActionSheet :action="pending" :busy="busy.is(pendingIndex)" @close="pending = null" @confirm="confirmed" />
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: auto;
}
/* A row of chips with no title is a toolbar: as tall as its chips, which sit in the middle,
   not a card-sized box with the chips at its foot. */
.chips.untitled {
  min-height: 0;
  justify-content: center;
}
.chips.untitled .row {
  margin-top: 0;
}
.act {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-height: 44px;
  padding: 0 16px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--ink) 9%, var(--surface));
  color: var(--ink);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  transition: transform 160ms var(--ease-spring), background-color 160ms;
}
.act:hover {
  background: color-mix(in oklab, var(--ink) 15%, var(--surface));
}
.act:active {
  transform: scale(0.96);
}
/* Big tiles: a grid of scene and script keys, each an icon over a title and a subtitle. */
.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 136px), 1fr));
  gap: 10px;
  margin-top: auto;
}
.big {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 10px;
  min-height: 108px;
  padding: 12px;
  border-radius: var(--radius-s);
  background: color-mix(in oklab, var(--ink) 6%, var(--surface));
  border: 1px solid color-mix(in oklab, var(--ink) 8%, transparent);
  color: var(--ink);
  text-align: start;
  transition: transform 160ms var(--ease-spring), background-color 160ms;
}
.big:hover {
  background: color-mix(in oklab, var(--accent) 12%, var(--surface));
}
.big:active {
  transform: scale(0.97);
}
.sym {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: var(--radius-dot, 50%);
  background: color-mix(in oklab, var(--accent) 16%, var(--surface));
  color: var(--accent);
}
.words {
  display: grid;
  gap: 2px;
  min-width: 0;
  margin-top: auto;
}
.words strong {
  font-family: var(--font-display);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  line-height: 1.2;
}
.words small {
  color: var(--ink-muted);
  font-size: var(--t-xs);
  line-height: 1.3;
}
.corner {
  position: absolute;
  top: 10px;
  inset-inline-end: 10px;
}
.conf {
  color: var(--ink-muted);
}
</style>
