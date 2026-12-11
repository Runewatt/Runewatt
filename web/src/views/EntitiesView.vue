<script setup lang="ts">
import { officialPluginId } from '@/plugins/identity'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { useUi } from '@/stores/ui'
import { useNow } from '@/composables/useNow'
import { cap, domainOf, entityName, iconFor, isActive, relativeTime, stateLabel } from '@/utils/entity'
import { fuzzyScore } from '@/utils/fuzzy'
import { aroundLink, common, t } from '@/i18n'
import { vRoving } from '@/composables/roving'

const hass = useHass()
const ui = useUi()
const plugins = usePlugins()
const registryById = computed(() => new Map(hass.registry.map((r) => [r.entity_id, r])))
function origin(id: string) {
  const platform = registryById.value.get(id)?.platform
  if (platform === 'runewatt') return id === 'sun.sun' ? t('pu.src_sun') : t('pu.src_builtin')
  if (platform === 'ha_bridge') return 'Home Assistant'
  if (!platform) return t('pu.src_unknown')
  return plugins.installed.find((p) => officialPluginId(p.id) === officialPluginId(platform))?.name ?? cap(platform.replace(/_/g, ' '))
}
onMounted(() => { void plugins.refresh() })
const now = useNow(30_000)
const route = useRoute()
const router = useRouter()
const plugin = computed(() => typeof route.query.plugin === 'string' ? officialPluginId(route.query.plugin) : null)
const area = computed(() => typeof route.query.area === 'string' ? route.query.area : null)
const areaLabel = computed(() => hass.areas.find((a) => a.area_id === area.value)?.name ?? area.value ?? '')
const inArea = computed(() => area.value ? new Set((hass.areaGroups.groups.get(area.value) ?? []).map((e) => e.entity_id)) : null)
const belongs = (id: string) =>
  (!plugin.value || hass.registry.some((r) => r.entity_id === id && officialPluginId(r.platform) === plugin.value)) && (!inArea.value || inArea.value.has(id))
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

const rows = computed(() => {
  const base = hass.entityList.filter((e) => belongs(e.entity_id) && (!domain.value || domainOf(e.entity_id) === domain.value))
  const withText = base.map((e) => {
    const area = hass.areaName(e.entity_id)
    return { e, area, name: registryById.value.get(e.entity_id)?.name || registryById.value.get(e.entity_id)?.original_name || entityName(e, area) }
  })
  if (!q.value.trim()) return withText
  return withText
    .map((r) => ({ r, s: fuzzyScore(q.value, `${r.name} ${r.area ?? ''} ${r.e.entity_id} ${stateLabel(r.e)} ${origin(r.e.entity_id)}`) }))
    .filter((x) => x.s >= 0)
    .sort((a, b) => b.s - a.s)
    .map((x) => x.r)
})

watch([q, domain, plugin, area], () => (active.value = 0))
const keys = computed(() => aroundLink(t('ent.keys'), 'key'))
/** A type's name: the plugin common dictionary's, or the domain itself. */
const typeName = (d: string) => common(`entity.${d}`) ?? cap(d.replace(/_/g, ' '))

/** Entities turned off from their settings: they have no state, so they're listed apart. */
const disabled = computed(() => hass.registry.filter((e) => e.disabled_by && belongs(e.entity_id)).sort((a, b) => a.entity_id.localeCompare(b.entity_id)))
async function enable(entityId: string) {
  await hass.edit({ type: 'config/entity_registry/update', entity_id: entityId, disabled_by: null }).catch(() => {})
}

function onListKey(e: KeyboardEvent) {
  const n = rows.value.length
  if (!n) return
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
      <p class="sub">{{ t('ent.sub', { count: plugin || area ? rows.length : hass.entityList.length }) }}<span class="keys">{{ ' ' + keys[0] }}<kbd>/</kbd>{{ keys[1] }}</span></p>
    </header>

    <p v-if="plugin" class="sub">{{ t('ent.plugin', { name: plugin }) }} <button type="button" class="link" @click="router.replace({ query: { ...route.query, plugin: undefined } })">{{ t('ent.show_all') }}</button></p>
    <p v-if="area" class="sub">{{ t('ent.area', { name: areaLabel }) }} <button type="button" class="link" @click="router.replace({ query: { ...route.query, area: undefined } })">{{ t('ent.show_all') }}</button></p>
    <div class="tools">
      <label class="searchbox">
        <Icon name="search" :size="18" />
        <span class="visually-hidden">{{ t('ent.search') }}</span>
        <input ref="search" v-model="q" class="sinput" type="search" :placeholder="t('ent.search_placeholder')" @keydown="onSearchKey" />
      </label>
      <div class="chips" role="radiogroup" v-roving :aria-label="t('ent.filter')">
        <button type="button" role="radio" class="chip" :aria-checked="domain === null" @click="domain = null">{{ t('ent.all') }} <span>{{ hass.entityList.length }}</span></button>
        <button v-for="[d, n] in domains" :key="d" type="button" role="radio" class="chip" :aria-checked="domain === d" @click="domain = domain === d ? null : d">
          {{ typeName(d) }} <span>{{ n }}</span>
        </button>
      </div>
    </div>

    <ul ref="listEl" class="list" role="listbox" :aria-label="t('nav.entities')" @keydown="onListKey">
      <li
        v-for="(r, i) in rows"
        :key="r.e.entity_id"
        :data-idx="i"
        role="option"
        :aria-selected="i === active"
        :tabindex="i === active ? 0 : -1"
        class="row"
        :class="{ on: isActive(r.e) }"
        @click="active = i; ui.openEntity(r.e.entity_id)"
        @focus="active = i"
      >
        <span class="ic"><Icon :name="iconFor(r.e)" :size="18" /></span>
        <span class="who">
          <span class="name">{{ r.name }}</span>
          <span class="eid">{{ r.e.entity_id }}</span>
          <span class="source">{{ origin(r.e.entity_id) }}</span>
        </span>
        <span class="area">{{ r.area ?? '' }}</span>
        <span class="state num">{{ stateLabel(r.e) }}</span>
        <span class="when">{{ relativeTime(r.e.last_changed, now) }}</span>
      </li>
      <li v-if="!rows.length" class="none" role="presentation">{{ t('ent.none', { q }) }}</li>
    </ul>

    <details v-if="disabled.length" class="disabled" data-testid="disabled-entities">
      <summary>{{ t('ent.disabled') }} <span>{{ disabled.length }}</span></summary>
      <p class="sub">{{ t('ent.disabled_sub') }}</p>
      <ul class="dlist">
        <li v-for="e in disabled" :key="e.entity_id">
          <span class="who">
            <span class="name">{{ e.name ?? e.original_name ?? e.entity_id }}</span>
            <span class="eid">{{ e.entity_id }}</span>
          </span>
          <button type="button" class="btn btn-small" @click="enable(e.entity_id)">{{ t('ent.turn_on') }}</button>
        </li>
      </ul>
    </details>
  </div>
</template>

<style scoped>
.source { font-size: var(--t-xs); color: var(--ink-muted); }
.page {
  max-width: 1100px;
}
.disabled {
  margin-top: 24px;
}
.disabled summary {
  cursor: pointer;
  font-weight: 700;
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
  font-weight: 700;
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
  border-radius: 99px;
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
  border-radius: 99px;
  background: var(--surface);
  border: var(--outline);
  font-size: var(--t-s);
  font-weight: 700;
  color: var(--ink-muted);
}
.chip span {
  color: var(--ink-faint);
  font-variant-numeric: tabular-nums;
}
.chip[aria-checked='true'] {
  background: var(--ink);
  color: var(--bg);
}
.chip[aria-checked='true'] span {
  color: color-mix(in oklab, var(--bg) 60%, transparent);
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
  border-radius: 50%;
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
  font-weight: 700;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.eid {
  font-size: var(--t-xs);
  color: var(--ink-faint);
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
/* Keyboard hints mean nothing on a touch screen. */
@media (hover: none) {
  .keys {
    display: none;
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
