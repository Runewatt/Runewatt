<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card, Section } from './types'
import { compileSectionOverride, type CompiledTheme } from './theme'
import type { DashboardTheme } from './types'
import DashCard from './DashCard.vue'
import { allHold, cardTitle, describeConditions, sectionNote } from './model'
import { ICONS, type IconName } from '@/components/icons'
import EntityBadges from './EntityBadges.vue'
import { useConditionContext } from './useVisibility'
import { useHass } from '@/stores/hass'
import { useDashboards } from './store'
import { t } from '@/i18n'
import { announce } from '@/composables/announce'
import { fingerDrop, followFinger, indexAt } from './fingerDrag'

const props = defineProps<{
  section: Section
  compiled: CompiledTheme | null
  theme: DashboardTheme | null
  editing?: boolean
  index: number
  total: number
}>()
const emit = defineEmits<{ editCard: [card: Card | null]; drag: [payload: { section: string; card: string } | null] }>()
const hass = useHass()
const store = useDashboards()

// Columns follow the section's setting, but never more than fit (~150px per column).
const grid = ref<HTMLElement | null>(null)
const width = ref(1200)
let ro: ResizeObserver | null = null
onMounted(() => {
  if (!grid.value || typeof ResizeObserver === 'undefined') return
  ro = new ResizeObserver(([e]) => (width.value = e!.contentRect.width))
  ro.observe(grid.value)
})
onBeforeUnmount(() => ro?.disconnect())
const cols = computed(() => Math.max(2, Math.min(props.section.columns ?? 6, Math.floor((width.value + 12) / 162))))

const vars = computed(() => compileSectionOverride(props.theme, props.section.theme_overrides))
const note = computed(() => sectionNote(props.section.cards, hass.entities))
const cond = useConditionContext()
const shown = computed(() => allHold(props.section.visible, cond.value))
const icon = computed(() => (props.section.icon && (props.section.icon in ICONS || props.section.icon.includes(':')) ? (props.section.icon as IconName) : null))
// A section named after a room drops the room from its tiles' names ("Kitchen Lamp" reads "Lamp");
// one named for a kind ("Lights", "Whole home") isn't a room.
const areaName = computed(() => {
  const title = props.section.title?.trim().toLowerCase()
  return title ? (hass.areas ?? []).find((a) => a.name.trim().toLowerCase() === title)?.name : undefined
})

function setSpan(n: number) {
  store.mutate((d) => {
    const s = d.sections.find((x) => x.id === props.section.id)
    if (!s) return
    if (n > 1) s.span = n
    else delete s.span
  })
}

// ---- drag and drop (editing only) ----
const dragId = ref<string | null>(null)
const dropAt = ref<number | null>(null)
function onDragStart(card: Card, ev: DragEvent) {
  dragId.value = card.id
  ev.dataTransfer?.setData('application/x-runewatt-card', JSON.stringify({ section: props.section.id, card: card.id }))
  if (ev.dataTransfer) ev.dataTransfer.effectAllowed = 'move'
  emit('drag', { section: props.section.id, card: card.id })
}
function onDragOver(ev: DragEvent) {
  if (!props.editing || !ev.dataTransfer?.types.includes('application/x-runewatt-card') || !grid.value) return
  ev.preventDefault()
  dropAt.value = indexAt(grid.value, ev.clientX, ev.clientY)
}
function onDrop2(ev: DragEvent) {
  const at = dropAt.value
  const raw = ev.dataTransfer?.getData('application/x-runewatt-card')
  dropAt.value = null
  if (!raw) return
  ev.preventDefault()
  const { section, card } = JSON.parse(raw) as { section: string; card: string }
  store.moveCard(section, card, props.section.id, at ?? undefined)
}

// By finger or pen (fingerDrag.ts), in any section. A mark that took a grid cell would move the
// cards under the finger as it appeared, so it's a bar on the side of the card it lands beside.
const fingerMark = computed(() => {
  const d = fingerDrop.value
  if (d?.section !== props.section.id || d.by === undefined || !d.side) return null
  // Dropping a card just before or after itself moves nothing: no mark.
  const own = dragId.value ? props.section.cards.findIndex((c) => c.id === dragId.value) : -1
  return own >= 0 && (d.at === own || d.at === own + 1) ? null : { by: d.by, side: d.side }
})
function onFingerDown(card: Card, ev: PointerEvent) {
  const cell = (ev.currentTarget as HTMLElement).closest<HTMLElement>('[data-card-id]')
  if (!props.editing || ev.pointerType === 'mouse' || !cell) return
  followFinger(ev, cell, {
    start: () => {
      dragId.value = card.id
      emit('drag', { section: props.section.id, card: card.id })
    },
    end: () => {
      dragId.value = null
      emit('drag', null)
    },
    drop: ({ section, at }) => store.moveCard(props.section.id, card.id, section, at),
  })
}

// From the keyboard: move, say where it went, and keep the grip focused (it may be in another section now).
async function step(card: Card, by: number) {
  const where = store.stepCard(props.section.id, card.id, by)
  if (!where) return
  const name = card.title || (card.entity && (hass.entities[card.entity]?.attributes.friendly_name as string | undefined)) || card.entity || cardTitle(card.type)
  announce(t('dc.moved', { card: name, position: where.index + 1, count: where.section.cards.length, section: where.section.title || t('ds.section') }))
  await nextTick()
  document.querySelector<HTMLElement>(`[data-card-id="${CSS.escape(card.id)}"] .grip`)?.focus()
}

function rename(ev: Event) {
  store.updateSection(props.section.id, { title: (ev.target as HTMLInputElement).value.slice(0, 60) })
}
</script>

<template>
  <section
    v-if="shown || editing"
    class="sec"
    :class="{ editing, tinted: !!vars['--section-bg'], 'hidden-now': !shown }"
    :style="{ ...vars, '--span': section.span ?? 1 }"
    :aria-label="section.title || t('ds.section')"
  >
    <div class="head">
      <template v-if="editing">
        <input class="title-input" :value="section.title ?? ''" :placeholder="t('ds.title')" :aria-label="t('ds.title')" maxlength="60" @change="rename" />
        <label class="cols">
          <span class="visually-hidden">{{ t('ds.columns') }}</span>
          <select :value="section.columns ?? 6" :aria-label="t('ds.columns')" @change="(e) => store.updateSection(section.id, { columns: Number((e.target as HTMLSelectElement).value) })">
            <option v-for="n in [2, 3, 4, 5, 6, 8, 10, 12]" :key="n" :value="n">{{ t('ds.n_columns', { count: n }) }}</option>
          </select>
        </label>
        <label v-if="(store.current?.columns ?? 1) > 1" class="cols">
          <span class="visually-hidden">{{ t('ds.width') }}</span>
          <select :value="section.span ?? 1" :aria-label="t('ds.width')" :title="t('ds.width_hint')" @change="(e) => setSpan(Number((e.target as HTMLSelectElement).value))">
            <option v-for="n in 4" :key="n" :value="n">{{ t('ds.spans', { count: n }) }}</option>
          </select>
        </label>
        <div class="sec-tools">
          <button class="icon-btn" type="button" :disabled="index === 0" :aria-label="t('ds.up')" @click="store.moveSection(section.id, -1)"><Icon name="up" :size="18" /></button>
          <button class="icon-btn" type="button" :disabled="index === total - 1" :aria-label="t('ds.down')" @click="store.moveSection(section.id, 1)"><Icon name="down" :size="18" /></button>
          <button class="icon-btn" type="button" :aria-label="t('ds.delete')" @click="store.removeSection(section.id)"><Icon name="trash" :size="18" /></button>
        </div>
      </template>
      <template v-else>
        <h2 v-if="section.title"><Icon v-if="icon" :name="icon" :size="22" class="sec-ic" />{{ section.title }}</h2>
        <span v-if="note" class="note">{{ note }}</span>
        <EntityBadges v-if="section.badges?.length" :ids="section.badges" class="sec-badges" />
      </template>
    </div>
    <p v-if="editing && section.visible" class="vis-note"><Icon name="eye" :size="14" /> {{ t(shown ? 'ds.shown_when' : 'ds.hidden_shown_when', { conditions: describeConditions(section.visible) }) }}</p>
    <div
      ref="grid"
      class="grid"
      :data-section-grid="section.id"
      :class="{ short: section.cards.length > 0 && section.cards.every((c) => c.type === 'mood') }"
      :style="{ gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))` }"
      @dragover="onDragOver"
      @dragleave="dropAt = null"
      @drop="onDrop2"
    >
      <template v-for="(c, i) in section.cards" :key="c.id">
        <div v-if="editing && dropAt === i" class="drop-mark" aria-hidden="true"></div>
        <DashCard
          :card="c"
          :compiled="compiled"
          :cols="cols"
          :design="section.columns ?? 6"
          :editing="editing"
          :area-name="areaName"
          :dragging="dragId === c.id"
          :class="fingerMark?.by === i ? `drop-${fingerMark.side}` : undefined"
          @settings="emit('editCard', c)"
          @remove="store.removeCard(section.id, c.id)"
          @resize="(dw, dh) => store.resizeCard(section.id, c.id, dw, dh)"
          @dragstart="(e) => onDragStart(c, e)"
          @dragend="(dragId = null), emit('drag', null)"
          @step="(by) => step(c, by)"
          @finger="(e) => onFingerDown(c, e)"
        />
      </template>
      <div v-if="editing && dropAt === section.cards.length" class="drop-mark" aria-hidden="true"></div>
      <button v-if="editing" class="add" type="button" @click="emit('editCard', null)">
        <Icon name="plus" :size="22" />
        <span>{{ t('ds.add_card') }}</span>
      </button>
    </div>
  </section>
</template>

<style scoped>
.sec {
  /* Re-read --ink here so a section palette override reaches inherited text. */
  color: var(--ink);
  margin-bottom: 40px;
  grid-column: span min(var(--span, 1), var(--dash-cols, 1));
  min-width: 0;
}
.hidden-now {
  opacity: 0.55;
}
.vis-note {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: -6px 0 12px;
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
/* An untitled section keeps a heading's room beside titled ones; one above another on a phone, it doesn't need it. */
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .head:empty {
    display: none;
  }
}
.head h2 {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}
.sec-ic {
  display: var(--heading-icon, inline-flex);
  color: var(--accent);
}
.sec-badges {
  margin-left: auto;
  align-self: center;
}
.sec.tinted {
  padding: 18px;
  border-radius: var(--radius-l);
  background: var(--section-bg);
}
.head {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 14px;
  margin-bottom: 14px;
  min-height: 36px;
}
.head h2 {
  font-size: var(--t-xl);
  font-stretch: 92%;
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  letter-spacing: var(--tracking, 0);
  text-transform: var(--title-transform, none);
}
.note {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-family: var(--label-font, var(--font-body));
  text-transform: var(--label-transform, none);
  font-variant-caps: var(--label-caps, normal);
  letter-spacing: var(--label-tracking, normal);
}
/* A theme's `headings.rule`: a hairline under the heading's line, with a short stub in the glow
   color under the title. */
.head:has(h2) {
  position: relative;
}
.head:has(h2)::before {
  content: '';
  display: var(--heading-rule, none);
  position: absolute;
  left: 0;
  right: 0;
  bottom: -5px;
  height: 3px;
  pointer-events: none;
  background:
    linear-gradient(var(--glow, var(--accent)), var(--glow, var(--accent))) left bottom / 77px 3px no-repeat,
    linear-gradient(var(--line), var(--line)) left bottom / 100% 1px no-repeat;
  filter: drop-shadow(0 0 calc(4px * var(--glow-k, 1)) color-mix(in oklab, var(--glow, var(--accent)) 55%, transparent));
}
/* A theme's `headings.bar`: a rounded bar in the accent color runs across the rest of the line. */
.head:has(h2)::after {
  content: '';
  display: var(--heading-bar, none);
  order: 1;
  flex: 1 1 48px;
  align-self: center;
  height: 10px;
  border-radius: var(--radius-pill);
  background: var(--accent);
}
.head .sec-badges {
  order: 2;
}
.editing .head {
  align-items: center;
}
.title-input {
  flex: 1 1 220px;
  min-width: 0;
  font: inherit;
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: var(--t-xl);
  background: transparent;
  color: var(--ink);
  border: none;
  border-bottom: 1.5px dashed var(--line);
  padding: 2px 0;
}
.title-input:focus {
  outline: none;
  border-bottom-color: var(--accent);
}
.cols select {
  min-height: 36px;
  padding: 0 10px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  color: var(--ink);
  border: 1px solid var(--line);
  font: inherit;
  font-size: var(--t-s);
}
.sec-tools {
  display: flex;
}
.grid {
  display: grid;
  gap: var(--dash-gap, 12px);
  /* Each card holds its rows to their least height (DashCard's --row-min), so a row of only
     a toolbar can be shorter than a row of cards. */
  grid-auto-rows: auto;
  grid-auto-flow: dense;
}
/* A row of mood tiles needs no more than their own height. */
.grid.short {
  --row-min: 84px;
}
.editing .grid {
  padding: 10px;
  margin: -10px;
  border-radius: var(--radius-l);
  background-image: radial-gradient(color-mix(in oklab, var(--ink) 16%, transparent) 1px, transparent 1.2px);
  background-size: 18px 18px;
}
.drop-before::after,
.drop-after::after,
.drop-above::after,
.drop-below::after {
  content: '';
  position: absolute;
  z-index: 3;
  inset: 0 auto 0 -8px;
  width: 4px;
  border-radius: var(--radius-pill);
  background: var(--accent);
  box-shadow: 0 0 0 3px var(--accent-soft);
  pointer-events: none;
}
.drop-after::after {
  inset: 0 -8px 0 auto;
}
.drop-above::after,
.drop-below::after {
  inset: -8px 0 auto;
  width: auto;
  height: 4px;
}
.drop-below::after {
  inset: auto 0 -8px;
}
.drop-mark {
  grid-column: span 1;
  border-radius: var(--radius-m);
  border: 2px solid var(--accent);
  background: var(--accent-soft);
  min-height: 136px;
}
.add {
  display: grid;
  place-content: center;
  justify-items: center;
  gap: 6px;
  min-height: 136px;
  border-radius: var(--radius-m);
  border: 1.5px dashed color-mix(in oklab, var(--ink) 30%, transparent);
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  transition: border-color 160ms, color 160ms, background-color 160ms;
}
.add:hover,
.add:focus-visible {
  border-color: var(--accent);
  color: var(--ink);
  background: var(--accent-soft);
}
</style>
