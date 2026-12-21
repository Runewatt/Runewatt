<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import CardMissing from './CardMissing.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { t } from '@/i18n'
import { entityName } from '@/utils/entity'
import { shareVerdict } from '@/share/link'
import { useTodoList, type TodoItem } from '@/composables/useTodoList'

// A shared list on a dashboard, like the groceries: type to add, tap to check off, from any
// screen, and every other screen showing it changes at once. Changes show here before the server
// answers; one it refuses is taken back and said.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const toasts = useToasts()
const id = computed(() => props.card.entity)
const entity = computed(() => (id.value ? hass.entities[id.value] : undefined))
const { items, failed, events } = useTodoList(() => (entity.value ? id.value : undefined))

const features = computed(() => Number(entity.value?.attributes.supported_features ?? 0))
/** The list offers this, and (on a share link) the link lets this screen do it. */
function can(flag: number, service: string) {
  if ((features.value & flag) === 0 || !id.value) return false
  return hass.mode !== 'share' || shareVerdict(hass.share, `todo.${service}`, [id.value]) !== 'no'
}
const live = computed(
  () =>
    !!hass.conn &&
    !hass.stale &&
    !!entity.value &&
    !['unavailable', 'unknown'].includes(entity.value.state) &&
    items.value !== null &&
    !failed.value,
)
const canAdd = computed(() => can(1, 'add_item'))
const canCheck = computed(() => can(4, 'update_item'))
const canClear = computed(() => can(2, 'remove_completed_items'))
const canMove = computed(() => can(8, 'move_item'))

// Changes not yet shown back by the server. A sent one goes at the next list the server sends
// (which has it), or after a while if none comes.
interface Adding { key: number; summary: string; sent: boolean }
const adding = ref<Adding[]>([])
const flips = ref<Record<string, { status: TodoItem['status']; sent: boolean }>>({})
let nextKey = 0
const timers = new Set<ReturnType<typeof setTimeout>>()
function later(fn: () => void) {
  const timer = setTimeout(() => { timers.delete(timer); fn() }, 6000)
  timers.add(timer)
}
onBeforeUnmount(() => timers.forEach(clearTimeout))
// The order of the open items while one is dragged, and after a move until the server shows it.
const dragged = ref<{ uid: string; uids: string[]; from: string[] } | null>(null)
const moved = ref<{ uids: string[]; sent: boolean; n: number } | null>(null)
let moves = 0
watch(events, () => {
  adding.value = adding.value.filter((a) => !a.sent)
  flips.value = Object.fromEntries(Object.entries(flips.value).filter(([, f]) => !f.sent))
  if (moved.value?.sent) moved.value = null
})
watch(id, () => { adding.value = []; flips.value = {}; dragged.value = null; moved.value = null })

const shown = computed(() => (items.value ?? []).map((i) => (flips.value[i.uid] ? { ...i, status: flips.value[i.uid]!.status } : i)))
const open = computed(() => {
  const list = shown.value.filter((i) => i.status !== 'completed')
  const uids = dragged.value?.uids ?? moved.value?.uids
  if (!uids) return list
  const at = new Map(uids.map((u, n) => [u, n]))
  return [...list].sort((a, b) => (at.get(a.uid) ?? Infinity) - (at.get(b.uid) ?? Infinity))
})
const done = computed(() => shown.value.filter((i) => i.status === 'completed'))
const openCount = computed(() => open.value.length + adding.value.length)
const showDone = ref(false)
const clearing = ref(false)
const title = computed(() => props.card.title || (entity.value ? entityName(entity.value) : ''))

function call(service: string, data: Record<string, unknown>) {
  return hass.callService('todo', service, data, { entity_id: id.value! }, { quiet: true })
}
function refused(e: unknown) {
  toasts.push(e instanceof Error && e.message ? e.message : t('tdc.failed'), 'error')
}

const draft = ref('')
async function add() {
  const summary = draft.value.trim()
  if (!summary || !live.value || !canAdd.value) return
  const entry: Adding = { key: nextKey++, summary, sent: false }
  adding.value = [...adding.value, entry]
  draft.value = ''
  try {
    await call('add_item', { item: summary })
    adding.value = adding.value.map((a) => (a.key === entry.key ? { ...a, sent: true } : a))
    later(() => { adding.value = adding.value.filter((a) => a.key !== entry.key) })
  } catch (e) {
    adding.value = adding.value.filter((a) => a.key !== entry.key)
    // Give the words back, unless something else was typed meanwhile.
    if (!draft.value) draft.value = summary
    refused(e)
  }
}

async function check(item: TodoItem) {
  if (!live.value || !canCheck.value || flips.value[item.uid]) return
  const status = item.status === 'completed' ? 'needs_action' : 'completed'
  const revision = entity.value?.attributes.supports_revision === true && item.revision ? { expected_revision: item.revision } : {}
  flips.value = { ...flips.value, [item.uid]: { status, sent: false } }
  try {
    await call('update_item', { item: item.uid, status, ...revision })
    flips.value = { ...flips.value, [item.uid]: { status, sent: true } }
    later(() => {
      const { [item.uid]: _drop, ...rest } = flips.value
      void _drop
      flips.value = rest
    })
  } catch (e) {
    const { [item.uid]: _drop, ...rest } = flips.value
    void _drop
    flips.value = rest
    refused(e)
  }
}

/** Put an item where it now is in `uids`: just after the open item before it, or first. */
async function place(uid: string, uids: string[]) {
  const at = uids.indexOf(uid)
  const previous = at > 0 ? uids[at - 1] : undefined
  const n = ++moves
  moved.value = { uids, sent: false, n }
  try {
    await call('move_item', previous ? { item: uid, previous_uid: previous } : { item: uid })
    if (moved.value?.n === n) moved.value = { uids, sent: true, n }
    later(() => { if (moved.value?.n === n) moved.value = null })
  } catch (e) {
    if (moved.value?.n === n) moved.value = null
    refused(e)
  }
}

/** Arrow keys on an item's handle move it up or down one. */
function step(item: TodoItem, e: KeyboardEvent) {
  const by = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0
  if (!by || !live.value || !canMove.value) return
  e.preventDefault()
  const uids = open.value.map((i) => i.uid)
  const from = uids.indexOf(item.uid)
  const to = from + by
  if (from < 0 || to < 0 || to >= uids.length) return
  uids.splice(from, 1)
  uids.splice(to, 0, item.uid)
  void place(item.uid, uids)
  // Moving the row in the page takes the focus off its handle: give it back.
  void nextTick(() => [...(openList.value?.querySelectorAll<HTMLElement>('li[data-uid]') ?? [])].find((li) => li.dataset.uid === item.uid)?.querySelector<HTMLElement>('.grip')?.focus())
}

// Dragging by the handle: the item takes the place the pointer is over as it goes, and is
// put there when let go.
const openList = ref<HTMLElement | null>(null)
function grab(item: TodoItem, e: PointerEvent) {
  if (!live.value || !canMove.value || e.button !== 0) return
  e.preventDefault()
  ;(e.currentTarget as Element).setPointerCapture?.(e.pointerId)
  const uids = open.value.map((i) => i.uid)
  dragged.value = { uid: item.uid, uids, from: uids }
}
function drag(e: PointerEvent) {
  const d = dragged.value
  if (!d || !openList.value) return
  const others = [...openList.value.querySelectorAll<HTMLElement>('li[data-uid]')].filter((li) => li.dataset.uid !== d.uid)
  const to = others.filter((li) => { const r = li.getBoundingClientRect(); return r.top + r.height / 2 < e.clientY }).length
  const uids = d.uids.filter((u) => u !== d.uid)
  uids.splice(to, 0, d.uid)
  if (uids.some((u, n) => u !== d.uids[n])) dragged.value = { ...d, uids }
}
function drop() {
  const d = dragged.value
  if (!d) return
  dragged.value = null
  if (d.uids.some((u, n) => u !== d.from[n])) void place(d.uid, d.uids)
}

async function clearDone() {
  if (!live.value || !canClear.value || clearing.value) return
  clearing.value = true
  try {
    await call('remove_completed_items', {})
  } catch (e) {
    refused(e)
  } finally {
    clearing.value = false
  }
}
</script>

<template>
  <CardMissing v-if="!entity" :entity="card.entity" />
  <div v-else class="dcard todo" :aria-busy="items === null && !failed">
    <div class="head">
      <span class="dcard-title">{{ title }}</span>
      <span v-if="items !== null" class="count">{{ openCount }}</span>
    </div>
    <form v-if="canAdd" class="add" @submit.prevent="add">
      <input
        v-model="draft"
        :aria-label="t('tdc.add_ph')"
        :placeholder="t('tdc.add_ph')"
        maxlength="1024"
        enterkeyhint="done"
        autocomplete="off"
        :disabled="!live"
      />
      <button type="submit" :aria-label="t('tdc.add')" :disabled="!live || !draft.trim()"><Icon name="plus" :size="16" /></button>
    </form>
    <p v-if="failed || ['unavailable', 'unknown'].includes(entity.state)" class="note" role="status">{{ t('tdc.unavailable') }}</p>
    <p v-else-if="items === null" class="note" role="status">{{ t('tdc.loading') }}</p>
    <p v-else-if="!openCount && !done.length" class="note">{{ t('tdc.empty') }}</p>
    <ul ref="openList" class="items">
      <li v-for="item in open" :key="item.uid" :data-uid="item.uid" :class="{ lifted: dragged?.uid === item.uid }">
        <button
          class="check"
          type="button"
          role="checkbox"
          aria-checked="false"
          :aria-label="t('tdc.check', { name: item.summary })"
          :disabled="!live || !canCheck"
          @click="check(item)"
        />
        <button v-if="hass.mode !== 'share'" class="text" type="button" @click="ui.openEntity(entity.entity_id)">{{ item.summary }}</button>
        <span v-else class="text">{{ item.summary }}</span>
        <button
          v-if="canMove && open.length > 1"
          class="grip"
          type="button"
          :aria-label="t('tdc.move', { name: item.summary })"
          :title="t('tdc.move', { name: item.summary })"
          aria-keyshortcuts="ArrowUp ArrowDown"
          :disabled="!live"
          @keydown="step(item, $event)"
          @pointerdown="grab(item, $event)"
          @pointermove="drag"
          @pointerup="drop"
          @pointercancel="drop"
        ><Icon name="drag" :size="16" /></button>
      </li>
      <li v-for="a in adding" :key="`new-${a.key}`" class="pending">
        <span class="check" aria-hidden="true" />
        <span class="text">{{ a.summary }}</span>
      </li>
    </ul>
    <template v-if="done.length">
      <div class="done-head">
        <button class="fold" type="button" :aria-expanded="showDone" @click="showDone = !showDone">
          <Icon name="chevron" :size="14" :class="{ turned: showDone }" />{{ t('tdc.done_n', { count: done.length }) }}
        </button>
        <button v-if="canClear" class="clear" type="button" :disabled="!live || clearing" @click="clearDone">{{ t('tdc.clear') }}</button>
      </div>
      <ul v-if="showDone" class="items done">
        <li v-for="item in done" :key="item.uid">
          <button
            class="check on"
            type="button"
            role="checkbox"
            aria-checked="true"
            :aria-label="t('tdc.uncheck', { name: item.summary })"
            :disabled="!live || !canCheck"
            @click="check(item)"
          ><Icon name="check" :size="14" /></button>
          <span class="text">{{ item.summary }}</span>
        </li>
      </ul>
    </template>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.todo { gap: 8px; }
.head { display: flex; align-items: baseline; justify-content: space-between; gap: 8px; }
.count {
  min-width: 22px;
  padding: 1px 7px;
  border-radius: 999px;
  background: var(--surface-2);
  color: var(--ink-muted);
  font-size: var(--t-s);
  text-align: center;
}
.add { display: flex; gap: 6px; }
.add input {
  flex: 1;
  min-width: 0;
  padding: 9px 10px;
  border: 1px solid var(--line);
  border-radius: var(--radius-s);
  background: var(--surface-2);
  color: var(--ink);
  font: inherit;
}
.add button {
  display: grid;
  place-items: center;
  width: 38px;
  border: 1px solid var(--line);
  border-radius: var(--radius-s);
  background: var(--accent);
  color: var(--accent-ink);
}
.add button:disabled { opacity: .45; }
.note { margin: 0; color: var(--ink-muted); font-size: var(--t-s); }
.items { list-style: none; margin: 0; padding: 0; overflow: auto; min-height: 0; }
.todo > .items:first-of-type { flex: 0 1 auto; }
.items li { display: flex; align-items: center; gap: 10px; padding: 5px 0; border-bottom: 1px solid var(--line); }
.items li:last-child { border-bottom: 0; }
.check {
  flex: 0 0 24px;
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 2px solid var(--ink-muted);
  border-radius: 50%;
  background: transparent;
  color: var(--accent-ink);
}
.check:not(:disabled):hover { border-color: var(--accent); }
.check.on { border-color: var(--accent); background: var(--accent); }
.check:disabled { opacity: .5; }
.text {
  flex: 1;
  min-width: 0;
  padding: 4px 0;
  border: 0;
  background: none;
  color: inherit;
  font: inherit;
  text-align: start;
  overflow-wrap: anywhere;
}
.pending { opacity: .55; }
.grip {
  flex: 0 0 auto;
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  padding: 0;
  border: 0;
  border-radius: var(--radius-s);
  background: none;
  color: var(--ink-faint);
  cursor: grab;
  touch-action: none;
}
.grip:not(:disabled):hover, .grip:focus-visible { color: var(--ink); }
.grip:disabled { opacity: .4; }
.lifted { background: var(--surface-2); }
.lifted .grip { cursor: grabbing; color: var(--ink); }
.done .text { text-decoration: line-through; color: var(--ink-muted); }
.done-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.fold, .clear {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 4px 2px;
  border: 0;
  background: none;
  color: var(--ink-muted);
  font: inherit;
  font-size: var(--t-s);
}
.fold .turned { transform: rotate(90deg); }
/* A finger gets more than the drawn circle and handle: an invisible ring around each. */
@media (pointer: coarse) {
  .check, .grip { position: relative; }
  .check::before, .grip::before { content: ''; position: absolute; inset: -8px; }
  .fold, .clear { min-height: 40px; }
}
.clear:disabled { opacity: .5; }
</style>
