<script setup lang="ts">
import { deviceName, findDevice } from '@/ha/registry'
import { officialPluginId } from '@/plugins/identity'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import DeviceSources from '@/components/DeviceSources.vue'
import DeviceSettings from '@/components/DeviceSettings.vue'
import EntityBulkBar from '@/components/EntityBulkBar.vue'
import { bulkCommands, range, runBulk, type BulkAction } from '@/utils/bulkEntities'
import { useAccounts } from '@/stores/accounts'
import { useToasts } from '@/stores/toasts'
import { markSeen } from '@/news'
import DeviceLabels from '@/components/DeviceLabels.vue'
import { sourceName } from '@/plugins/sourceName'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { useUi } from '@/stores/ui'
import { useNow } from '@/composables/useNow'
import { cap, domainOf, entityName, iconFor, isActive, relativeTime, stateLabel } from '@/utils/entity'
import { fuzzyScore } from '@/utils/fuzzy'
import { aroundLink, common, t } from '@/i18n'
import { vRoving } from '@/composables/roving'
import { useBusy, vBusy } from '@/composables/busy'

const hass = useHass()
const ui = useUi()
const plugins = usePlugins()
const devicesById = computed(() => new Map(hass.devices.map((d) => [d.id, d])))
const registryById = computed(() => new Map(hass.registry.map((r) => [r.entity_id, r])))
function origin(id: string) {
  const platform = registryById.value.get(id)?.platform
  if (platform === 'runewatt' && id === 'sun.sun') return t('pu.src_sun')
  return sourceName(platform, plugins.installed)
}
onMounted(() => { void plugins.refresh() })
const now = useNow(30_000)
const route = useRoute()
const router = useRouter()
const plugin = computed(() => typeof route.query.plugin === 'string' ? officialPluginId(route.query.plugin) : null)
// A link made before its device was joined into another still opens that device.
const device = computed(() => {
  const id = typeof route.query.device === 'string' ? route.query.device : null
  return id && (findDevice(hass.devices, id)?.id ?? id)
})
const deviceLabel = computed(() => { const d = device.value && devicesById.value.get(device.value); return d ? deviceName(d) : device.value ?? '' })
const area = computed(() => typeof route.query.area === 'string' ? route.query.area : null)
const areaLabel = computed(() => hass.areas.find((a) => a.area_id === area.value)?.name ?? area.value ?? '')
const inArea = computed(() => area.value ? new Set((hass.areaGroups.groups.get(area.value) ?? []).map((e) => e.entity_id)) : null)
const belongs = (id: string) =>
  (!plugin.value || hass.registry.some((r) => r.entity_id === id && officialPluginId(r.platform) === plugin.value)) && (!inArea.value || inArea.value.has(id)) && (!device.value || registryById.value.get(id)?.device_id === device.value)
const q = ref('')
const domain = ref<string | null>(null)
const active = ref(0)
const search = ref<HTMLInputElement | null>(null)
const listEl = ref<HTMLElement | null>(null)

const domains = computed(() => {
  const counts = new Map<string, number>()
  for (const e of hass.entityList.filter((e) => belongs(e.entity_id))) counts.set(domainOf(e.entity_id), (counts.get(domainOf(e.entity_id)) ?? 0) + 1)
  return [...counts.entries()].sort((a, b) => b[1] - a[1])
})

const filteredRows = computed(() => {
  const base = hass.entityList.filter((e) => belongs(e.entity_id) && (!domain.value || domainOf(e.entity_id) === domain.value))
  const withText = base.map((e) => {
    const area = hass.areaName(e.entity_id)
    const entry = registryById.value.get(e.entity_id)
    const device = entry?.device_id ? devicesById.value.get(entry.device_id) : undefined
    const name = entry?.name || (entry?.original_name ? cap(entry.original_name.replace(/_/g, ' ')) : entityName(e, area))
    return { e, area, name, device, deviceId: entry?.device_id, platform: entry?.platform ?? '' }
  })
  if (!q.value.trim()) return withText
  return withText
    .map((r) => ({ r, s: fuzzyScore(q.value, `${r.name} ${r.device ? `${deviceName(r.device)} ${r.device.manufacturer ?? ''} ${r.device.model ?? ''}` : ''} ${r.area ?? ''} ${r.e.entity_id} ${stateLabel(r.e)} ${origin(r.e.entity_id)}`) }))
    .filter((x) => x.s >= 0)
    .sort((a, b) => b.s - a.s)
    .map((x) => x.r)
})

const groups = computed(() => {
  const grouped = new Map<string, { key: string; title: string; detail: string; rows: (typeof filteredRows.value[number] & { index: number })[] }>()
  for (const row of filteredRows.value) {
    const key = row.deviceId ?? `source:${row.platform}`
    let group = grouped.get(key)
    if (!group) {
      group = { key, title: row.device ? deviceName(row.device) : origin(row.e.entity_id),
        detail: row.device ? [row.device.manufacturer, row.device.model, origin(row.e.entity_id)].filter(Boolean).join(' · ') : t('ent.no_device'), rows: [] }
      grouped.set(key, group)
    }
    group.rows.push({ ...row, index: 0 })
  }
  const result = [...grouped.values()]
  if (!q.value.trim()) result.sort((a, b) => a.title.localeCompare(b.title))
  let index = 0
  for (const group of result) for (const row of group.rows) row.index = index++
  return result
})
const rows = computed(() => groups.value.flatMap((g) => g.rows))
const total = computed(() => hass.entityList.filter((e) => belongs(e.entity_id)).length)

watch([q, domain, plugin, area, device], () => (active.value = 0))
const keys = computed(() => aroundLink(t('ent.keys'), 'key'))
/** A type's name: the plugin common dictionary's, or the domain itself. */
const typeName = (d: string) => common(`entity.${d}`) ?? cap(d.replace(/_/g, ' '))

/** Entities turned off from their settings: they have no state, so they're listed apart. */
const disabled = computed(() => hass.registry.filter((e) => e.disabled_by && belongs(e.entity_id)).sort((a, b) => a.entity_id.localeCompare(b.entity_id)))
const enabling = useBusy()
function enable(entityId: string) {
  return enabling.run(entityId, () => hass.edit({ type: 'config/entity_registry/update', entity_id: entityId, disabled_by: null }).catch(() => {}))
}

// ---- selecting several (admins: the registry commands need registry:write)
const accounts = useAccounts()
const toasts = useToasts()
const canEdit = computed(() => hass.mode === 'demo' || !!accounts.me?.is_admin)
const selecting = ref(false)
const selected = ref(new Set<string>())
/** Where a shift-click range starts: the last one picked. */
let anchor: string | null = null
const order = computed(() => rows.value.map((r) => r.e.entity_id))
const busy = ref(false)
/** Nothing provides it any more: the same rule as an entity's own Remove. */
const removable = (id: string) => hass.entities[id]?.attributes.restored === true
const removableCount = computed(() => [...selected.value].filter(removable).length)
const hiddenByUser = (id: string) => registryById.value.get(id)?.hidden_by === 'user'

function toggle(id: string) {
  const next = new Set(selected.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  selected.value = next
  anchor = id
}
/** Pick one (shift: everything from the last one picked to it) and start selecting. */
function pick(id: string, shift: boolean) {
  selecting.value = true
  if (shift && anchor !== null) selected.value = new Set([...selected.value, ...range(order.value, anchor, id)])
  else toggle(id)
}
function selectAll() {
  selected.value = new Set([...selected.value, ...order.value])
}
function stopSelecting() {
  selecting.value = false
  selected.value = new Set()
  anchor = null
}

function onRowClick(r: { index: number; e: { entity_id: string } }, ev: MouseEvent) {
  active.value = r.index
  if (pressed) {
    pressed = false
    return
  }
  if (canEdit.value && (selecting.value || ev.shiftKey || ev.ctrlKey || ev.metaKey)) pick(r.e.entity_id, ev.shiftKey)
  else ui.openEntity(r.e.entity_id)
}
/** The icon is the row's checkbox for a mouse; a finger long-presses the row instead. */
function onIconClick(r: { index: number; e: { entity_id: string } }, ev: MouseEvent) {
  const touch = (ev as PointerEvent).pointerType === 'touch' || (ev as PointerEvent).pointerType === 'pen'
  if (!canEdit.value || (touch && !selecting.value)) return onRowClick(r, ev)
  active.value = r.index
  pick(r.e.entity_id, ev.shiftKey)
}

// Long-press on a touch screen starts selecting with that row.
const LONG_PRESS_MS = 500
let pressTimer: ReturnType<typeof setTimeout> | null = null
/** A long-press just picked a row: the click that ends it doesn't open it too. */
let pressed = false
function pressStart(id: string, ev: PointerEvent) {
  cancelPress()
  pressed = false
  if (!canEdit.value || ev.pointerType === 'mouse') return
  pressTimer = setTimeout(() => {
    pressTimer = null
    pressed = true
    pick(id, false)
  }, LONG_PRESS_MS)
}
/** No menu for the long-press that picked a row. */
function onContextMenu(ev: Event) {
  if (pressed) ev.preventDefault()
}
function cancelPress() {
  if (pressTimer) clearTimeout(pressTimer)
  pressTimer = null
}
onBeforeUnmount(cancelPress)

async function act(action: BulkAction) {
  const msgs = bulkCommands(action, selected.value, registryById.value, removable)
  if (!msgs.length) {
    toasts.push(t('bulk.nothing'), 'info')
    return
  }
  if (action.kind === 'disable' && !confirm(t('bulk.disable_confirm', { count: msgs.length }))) return
  if (action.kind === 'remove' && !confirm(t('bulk.remove_confirm', { count: msgs.length }))) return
  const c = hass.conn
  if (!c || hass.stale !== null) {
    toasts.push(t('aus.not_connected'), 'error')
    return
  }
  busy.value = true
  markSeen('bulk-entities')
  try {
    const r = await runBulk(msgs, (m) => c.sendMessagePromise(m))
    if (r.failed.length) toasts.push(t('bulk.failed', { count: r.failed.length, done: r.done.length, message: r.failed[0]!.message }), 'error')
    else toasts.push(t(`bulk.done_${action.kind}`, { count: r.done.length }), 'success')
    // Disabled and removed ones leave the list, so they leave the selection too.
    if (action.kind === 'disable' || action.kind === 'remove') {
      const gone = new Set(r.done)
      selected.value = new Set([...selected.value].filter((id) => !gone.has(id)))
    }
  } finally {
    busy.value = false
    void hass.loadRegistries()
  }
}

function onListKey(e: KeyboardEvent) {
  const n = rows.value.length
  if (!n) return
  if (e.key === ' ' && canEdit.value) {
    const r = rows.value[active.value]
    if (r) pick(r.e.entity_id, e.shiftKey)
    e.preventDefault()
    return
  }
  if (e.key === 'Escape' && selecting.value) {
    stopSelecting()
    e.preventDefault()
    return
  }
  if (e.key === 'ArrowDown' || e.key === 'j') active.value = Math.min(n - 1, active.value + 1)
  else if (e.key === 'ArrowUp' || e.key === 'k') active.value = Math.max(0, active.value - 1)
  else if (e.key === 'Home') active.value = 0
  else if (e.key === 'End') active.value = n - 1
  else if (e.key === 'Enter') {
    const r = rows.value[active.value]
    if (r) ui.openEntity(r.e.entity_id)
    return
  } else return
  e.preventDefault()
  nextTick(() => {
    const el = listEl.value?.querySelector<HTMLElement>(`[data-idx="${active.value}"]`)
    el?.focus()
    el?.scrollIntoView({ block: 'nearest' })
  })
}

function onSearchKey(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') {
    e.preventDefault()
    listEl.value?.querySelector<HTMLElement>('[data-idx="0"]')?.focus()
  } else if (e.key === 'Enter') {
    const r = rows.value[0]
    if (r) ui.openEntity(r.e.entity_id)
  }
}

function slash(e: KeyboardEvent) {
  const tag = (e.target as HTMLElement)?.tagName
  if (e.key === '/' && tag !== 'INPUT' && tag !== 'TEXTAREA') {
    e.preventDefault()
    search.value?.focus()
  }
}
onMounted(() => window.addEventListener('keydown', slash))
onBeforeUnmount(() => window.removeEventListener('keydown', slash))
</script>

<template>
  <div class="page">
    <header class="head">
      <h1>{{ t('nav.entities') }}</h1>
      <p class="sub">{{ t('ent.sub', { count: total }) }}<span class="keys">{{ ' ' + keys[0] }}<kbd>/</kbd>{{ keys[1] }}</span></p>
    </header>

    <p v-if="plugin" class="sub">{{ t('ent.plugin', { name: plugin }) }} <button type="button" class="link" @click="router.replace({ query: { ...route.query, plugin: undefined } })">{{ t('ent.show_all') }}</button></p>
    <p v-if="area" class="sub">{{ t('ent.area', { name: areaLabel }) }} <button type="button" class="link" @click="router.replace({ query: { ...route.query, area: undefined } })">{{ t('ent.show_all') }}</button></p>
    <p v-if="device" class="sub">{{ deviceLabel }} <button type="button" class="link" @click="router.replace({ query: { ...route.query, device: undefined } })">{{ t('ent.show_all') }}</button></p>
    <DeviceSettings v-if="device" :device-id="device" />
    <DeviceLabels v-if="device && hass.mode !== 'share'" :device-id="device" />
    <DeviceSources v-if="device" :device-id="device" />
    <div class="tools">
      <div class="searchrow">
        <label class="searchbox">
          <Icon name="search" :size="18" />
          <span class="visually-hidden">{{ t('ent.search') }}</span>
          <input ref="search" v-model="q" class="sinput" type="search" :placeholder="t('ent.search_placeholder')" @keydown="onSearchKey" />
        </label>
        <button v-if="canEdit && !selecting" type="button" class="btn btn-small btn-ghost" data-testid="bulk-select" :title="t('bulk.select_hint')" @click="selecting = true">
          <Icon name="check" :size="16" />{{ t('bulk.select') }}
        </button>
      </div>
      <div class="chips" role="radiogroup" v-roving :aria-label="t('ent.filter')">
        <button type="button" role="radio" class="chip" :aria-checked="domain === null" @click="domain = null">{{ t('ent.all') }} <span>{{ total }}</span></button>
        <button v-for="[d, n] in domains" :key="d" type="button" role="radio" class="chip" :aria-checked="domain === d" @click="domain = domain === d ? null : d">
          {{ typeName(d) }} <span>{{ n }}</span>
        </button>
      </div>
    </div>

    <div ref="listEl" class="list" :class="{ selecting }" role="listbox" :aria-label="t('nav.entities')" :aria-multiselectable="selecting || undefined" @keydown="onListKey">
      <div v-for="(group, groupIndex) in groups" :key="group.key" role="group" :aria-labelledby="`device-title-${groupIndex}`">
      <div class="device-head" aria-hidden="true">
        <h2 :id="`device-title-${groupIndex}`">{{ group.title }}</h2><span>{{ group.rows.length }}</span>
        <p>{{ group.detail }}</p>
      </div>
      <div
        v-for="r in group.rows"
        :key="r.e.entity_id"
        :data-idx="r.index"
        role="option"
        :aria-selected="selecting ? selected.has(r.e.entity_id) : r.index === active"
        :tabindex="r.index === active ? 0 : -1"
        class="row"
        :class="{ on: isActive(r.e), picked: selecting && selected.has(r.e.entity_id) }"
        :data-entity="r.e.entity_id"
        @click="onRowClick(r, $event)"
        @focus="active = r.index"
        @pointerdown="pressStart(r.e.entity_id, $event)"
        @pointerup="cancelPress"
        @pointerleave="cancelPress"
        @pointercancel="cancelPress"
        @contextmenu="onContextMenu"
      >
        <span class="ic" :class="{ pick: canEdit }" @click.stop="onIconClick(r, $event)">
          <Icon :name="selecting && selected.has(r.e.entity_id) ? 'check' : iconFor(r.e)" :size="18" />
        </span>
        <span class="who">
          <span class="name">{{ r.name }}<span v-if="hiddenByUser(r.e.entity_id)" class="tag">{{ t('bulk.hidden_tag') }}</span></span>
          <span class="eid">{{ r.e.entity_id }}</span>
        </span>
        <span class="area">{{ r.area ?? '' }}</span>
        <span class="state num">{{ stateLabel(r.e) }}</span>
        <span class="when">{{ relativeTime(r.e.last_changed, now) }}</span>
      </div>
      </div>
    </div>
    <p v-if="!rows.length" class="none">{{ t('ent.none', { q }) }}</p>
    <EntityBulkBar v-if="selecting" :count="selected.size" :shown="order.length" :removable="removableCount" :busy="busy" @act="act" @all="selectAll" @done="stopSelecting" />

    <details v-if="disabled.length" class="disabled" data-testid="disabled-entities">
      <summary>{{ t('ent.disabled') }} <span>{{ disabled.length }}</span></summary>
      <p class="sub">{{ t('ent.disabled_sub') }}</p>
      <ul class="dlist">
        <li v-for="e in disabled" :key="e.entity_id">
          <input v-if="selecting" type="checkbox" class="pickbox" :checked="selected.has(e.entity_id)" :aria-label="t('bulk.pick', { name: e.name ?? e.original_name ?? e.entity_id })" :data-pick="e.entity_id" @change="toggle(e.entity_id)" />
          <span class="who">
            <span class="name">{{ e.name ?? e.original_name ?? e.entity_id }}</span>
            <span class="eid">{{ e.entity_id }}</span>
          </span>
          <button v-busy="enabling.is(e.entity_id)" type="button" class="btn btn-small" @click="enable(e.entity_id)">{{ t('ent.turn_on') }}</button>
        </li>
      </ul>
    </details>
  </div>
</template>

<style scoped>
.device-head { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 10px; padding: 16px; border-top: 1px solid var(--line); background: var(--surface-2); }
.device-head:first-child { border-top: 0; }
.device-head h2 { font-size: var(--t-l); overflow-wrap: anywhere; }
.device-head span, .device-head p { color: var(--ink-muted); font-size: var(--t-xs); }
.device-head p { margin: 0; width: 100%; }
.page {
  max-width: 1100px;
}
.searchrow {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}
.searchrow .searchbox {
  flex: 1;
  min-width: min(100%, 260px);
}
.ic.pick {
  cursor: pointer;
}
/* For a mouse, the icon turns into the row's checkbox. */
@media (hover: hover) {
  .row:hover .ic.pick {
    box-shadow: inset 0 0 0 1.5px var(--ink-muted);
  }
}
.selecting .ic {
  box-shadow: inset 0 0 0 1.5px var(--ink-muted);
}
.row.picked {
  background: var(--selection-soft);
}
.row.picked .ic {
  background: var(--accent);
  color: var(--accent-ink);
  box-shadow: none;
}
.tag {
  margin-left: 8px;
  padding: 0 6px;
  border-radius: var(--radius-pill);
  border: 1px solid var(--line);
  color: var(--ink-muted);
  font-size: var(--t-xs);
  font-weight: 400;
}
.pickbox {
  width: 20px;
  height: 20px;
  flex: none;
  accent-color: var(--accent);
}
.disabled {
  margin-top: 24px;
}
.disabled summary {
  cursor: pointer;
  font-weight: var(--weight-strong);
}
.disabled summary span {
  color: var(--ink-muted);
  font-weight: 400;
  margin-left: 4px;
}
.dlist {
  list-style: none;
  margin: 8px 0 0;
  padding: 0;
}
.dlist li {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 8px 0;
  border-top: var(--outline);
}
.head h1 {
  font-size: var(--t-3xl);
  font-stretch: 85%;
}
.sub {
  color: var(--ink-muted);
  margin-top: 6px;
}
kbd {
  font: inherit;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  border: 1px solid var(--line);
  border-radius: 5px;
  padding: 0 6px;
}
.tools {
  margin: 26px 0 16px;
  display: grid;
  gap: 14px;
}
.searchbox {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 16px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1.5px solid var(--line);
  color: var(--ink-muted);
  max-width: 560px;
  transition: border-color 160ms;
}
.searchbox:focus-within {
  border-color: var(--accent);
}
.sinput {
  flex: 1;
  min-height: 50px;
  border: 0;
  background: transparent;
  outline: none;
  color: var(--ink);
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.chip {
  display: inline-flex;
  gap: 6px;
  align-items: center;
  min-height: 34px;
  padding: 0 12px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: var(--outline);
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.chip span {
  color: var(--ink-muted);
  font-variant-numeric: tabular-nums;
}
.chip[aria-checked='true'] {
  background: var(--chosen);
  color: var(--chosen-ink);
}
.chip[aria-checked='true'] span {
  color: color-mix(in oklab, var(--bg) 75%, var(--ink));
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  overflow: hidden;
}
.row {
  display: grid;
  grid-template-columns: 36px minmax(0, 2.2fr) minmax(0, 1fr) minmax(0, 1fr) 90px;
  align-items: center;
  gap: 14px;
  padding: 10px 16px;
  cursor: pointer;
  border-top: 1px solid var(--line);
  outline: none;
}
.row:first-child {
  border-top: 0;
}
.row:hover {
  background: var(--surface-2);
}
.row[aria-selected='true']:focus-visible,
.row:focus-visible {
  background: var(--selection-soft);
  box-shadow: inset 3px 0 0 var(--selection);
}
.ic {
  display: grid;
  place-items: center;
  width: 34px;
  height: 34px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.row.on .ic {
  background: var(--on-soft);
  color: var(--on);
}
.who {
  display: grid;
  min-width: 0;
}
.name {
  font-weight: var(--weight-strong);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.eid {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.area,
.when {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.state {
  font-variant-numeric: tabular-nums;
}
.when {
  text-align: right;
}
.none {
  padding: 24px 16px;
  color: var(--ink-muted);
}
/* A long-press picks the row instead of selecting its text. */
@media (pointer: coarse) {
  .row {
    -webkit-user-select: none;
    user-select: none;
    -webkit-touch-callout: none;
  }
}
/* Keyboard hints mean nothing on a touch screen. */
@media (hover: none) {
  .keys {
    display: none;
  }
}
/* Room above and below the filter row for the chips' finger-sized hit areas (base.css), inside its scroller. */
@media (pointer: coarse) {
  .chips {
    padding-block: 5px;
    margin-block: -5px;
  }
}
@media (max-width: 760px) {
  /* One row of filters that scrolls sideways, edge to edge, instead of seven wrapped rows. */
  .chips {
    flex-wrap: nowrap;
    overflow-x: auto;
    scrollbar-width: none;
    margin-inline: -16px;
    padding-inline: 16px;
    scroll-padding-inline: 16px;
  }
  .chip {
    flex: none;
  }
  .row {
    grid-template-columns: 36px 1fr auto;
  }
  .area,
  .when {
    display: none;
  }
}
</style>
