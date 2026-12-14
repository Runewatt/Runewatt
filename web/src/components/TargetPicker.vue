<script setup lang="ts">
// Areas, devices and entities to show, for the History and Logbook pages: a search field that
// suggests them as you type, and what's chosen as chips with a remove button.
import { computed, ref, useId } from 'vue'
import { useHass } from '@/stores/hass'
import { entityName, iconFor } from '@/utils/entity'
import { deviceName } from '@/ha/registry'
import type { HassEntity } from '@/ha/types'
import { t } from '@/i18n'
import Icon from '@/components/Icon.vue'
import type { IconName } from '@/components/icons'
import { matches, type Target, type TargetKind } from '@/history/targets'
import type { Selection } from '@/history/model'

const props = defineProps<{
  /** Entities that may be chosen (all, when left out). */
  filter?: (e: HassEntity) => boolean
}>()
const model = defineModel<Selection>({ required: true })

const hass = useHass()
const id = useId()
const q = ref('')
const open = ref(false)
const active = ref(0)
const input = ref<HTMLInputElement | null>(null)

const entities = computed(() => hass.entityList.filter((e) => !props.filter || props.filter(e)))
const all = computed<Target[]>(() => {
  const allowed = new Set(entities.value.map((e) => e.entity_id))
  const ownerOf = hass.entityDevice
  const withEntities = new Set(Object.entries(ownerOf).filter(([e]) => allowed.has(e)).map(([, d]) => d))
  const areaIds = new Set([...hass.areaGroups.groups].filter(([, list]) => list.some((e) => allowed.has(e.entity_id))).map(([a]) => a))
  return [
    ...hass.areas.filter((a) => areaIds.has(a.area_id)).map((a): Target => ({ kind: 'area', id: a.area_id, label: a.name })),
    ...hass.devices
      .filter((d) => withEntities.has(d.id))
      .map((d): Target => ({ kind: 'device', id: d.id, label: deviceName(d), hint: hass.areas.find((a) => a.area_id === d.area_id)?.name })),
    ...entities.value.map((e): Target => ({ kind: 'entity', id: e.entity_id, label: entityName(e), hint: hass.areaName(e.entity_id) ?? e.entity_id })),
  ]
})

const listOf: Record<TargetKind, keyof Selection> = { area: 'areas', device: 'devices', entity: 'entities' }
const isChosen = (x: Pick<Target, 'kind' | 'id'>) => model.value[listOf[x.kind]].includes(x.id)
const results = computed(() => (open.value ? matches(q.value, all.value, isChosen) : []))

function add(x: Target) {
  const key = listOf[x.kind]
  model.value = { ...model.value, [key]: [...model.value[key], x.id] }
  q.value = ''
  active.value = 0
  input.value?.focus()
}
function remove(kind: TargetKind, x: string) {
  const key = listOf[kind]
  model.value = { ...model.value, [key]: model.value[key].filter((v) => v !== x) }
}
function clear() {
  model.value = { entities: [], areas: [], devices: [] }
}

const chips = computed(() => {
  const label = (kind: TargetKind, x: string): string => {
    if (kind === 'area') return hass.areas.find((a) => a.area_id === x)?.name ?? x
    if (kind === 'device') {
      const d = hass.devices.find((d) => d.id === x)
      return d ? deviceName(d) : x
    }
    const e = hass.entities[x]
    return e ? entityName(e) : x
  }
  const icon = (kind: TargetKind, x: string): IconName => {
    if (kind === 'area') return 'home'
    if (kind === 'device') return 'cpu'
    const e = hass.entities[x]
    return e ? iconFor(e) : 'dot'
  }
  return (['area', 'device', 'entity'] as const).flatMap((kind) => model.value[listOf[kind]].map((x) => ({ kind, id: x, label: label(kind, x), icon: icon(kind, x) })))
})

function iconOf(x: Target): IconName {
  if (x.kind === 'area') return 'home'
  if (x.kind === 'device') return 'cpu'
  const e = hass.entities[x.id]
  return e ? iconFor(e) : 'dot'
}
const kindWord: Record<TargetKind, 'tgt.area' | 'tgt.device' | 'tgt.entity'> = { area: 'tgt.area', device: 'tgt.device', entity: 'tgt.entity' }

function onKey(e: KeyboardEvent) {
  const n = results.value.length
  if (e.key === 'ArrowDown') {
    open.value = true
    active.value = n ? (active.value + 1) % n : 0
    e.preventDefault()
  } else if (e.key === 'ArrowUp') {
    active.value = n ? (active.value - 1 + n) % n : 0
    e.preventDefault()
  } else if (e.key === 'Enter') {
    const pick = results.value[active.value]
    if (pick) {
      add(pick)
      e.preventDefault()
    }
  } else if (e.key === 'Escape') {
    if (open.value) {
      open.value = false
      e.stopPropagation()
    }
  } else if (e.key === 'Backspace' && !q.value && chips.value.length) {
    const last = chips.value[chips.value.length - 1]!
    remove(last.kind, last.id)
  }
}
// The suggestions keep focus in the field (mousedown is prevented on them), so leaving it closes them.
const onBlur = () => (open.value = false)
const optionId = (x: Target) => `${id}-${x.kind}-${x.id}`
</script>

<template>
  <div class="picker">
    <div class="field">
      <label class="searchbox">
        <Icon name="search" :size="18" />
        <span class="visually-hidden">{{ t('tgt.search') }}</span>
        <input
          ref="input"
          v-model="q"
          class="sinput"
          type="text"
          role="combobox"
          :aria-expanded="open && results.length > 0"
          :aria-controls="`${id}-list`"
          :aria-activedescendant="open && results[active] ? optionId(results[active]!) : undefined"
          aria-autocomplete="list"
          autocomplete="off"
          spellcheck="false"
          :placeholder="t('tgt.placeholder')"
          data-testid="target-search"
          @focus="open = true"
          @input="(open = true), (active = 0)"
          @keydown="onKey"
          @blur="onBlur"
        />
      </label>
      <ul v-show="open && results.length" :id="`${id}-list`" class="options" role="listbox" :aria-label="t('tgt.suggestions')">
        <li
          v-for="(x, i) in results"
          :id="optionId(x)"
          :key="optionId(x)"
          role="option"
          :aria-selected="i === active"
          class="option"
          :data-testid="`target-option-${x.kind}-${x.id}`"
          @mousedown.prevent
          @click="add(x)"
          @mousemove="active = i"
        >
          <Icon :name="iconOf(x)" :size="16" />
          <span class="olabel">{{ x.label }}</span>
          <span v-if="x.hint" class="ohint">{{ x.hint }}</span>
          <span class="okind">{{ t(kindWord[x.kind]) }}</span>
        </li>
      </ul>
    </div>
    <ul v-if="chips.length" class="chosen" :aria-label="t('tgt.chosen')">
      <li v-for="c in chips" :key="`${c.kind}-${c.id}`" class="tchip" :data-testid="`target-chip-${c.kind}-${c.id}`">
        <Icon :name="c.icon" :size="14" />
        <span>{{ c.label }}</span>
        <button type="button" class="tremove" :aria-label="t('tgt.remove', { name: c.label })" @click="remove(c.kind, c.id)"><Icon name="close" :size="14" /></button>
      </li>
      <li v-if="chips.length > 1"><button type="button" class="btn btn-small" data-testid="target-clear" @click="clear">{{ t('tgt.clear') }}</button></li>
    </ul>
  </div>
</template>

<style scoped>
.picker {
  display: grid;
  gap: 10px;
  min-width: 0;
}
.field {
  position: relative;
  max-width: 560px;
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
  transition: border-color 160ms;
}
.searchbox:focus-within {
  border-color: var(--accent);
}
.sinput {
  flex: 1;
  min-width: 0;
  min-height: 46px;
  border: 0;
  background: transparent;
  outline: none;
  color: var(--ink);
}
.options {
  position: absolute;
  z-index: 20;
  inset-inline: 0;
  top: calc(100% + 6px);
  max-height: min(360px, 50vh);
  overflow-y: auto;
  list-style: none;
  margin: 0;
  padding: 6px;
  border-radius: var(--radius-m);
  background: var(--surface-solid);
  border: 1px solid var(--line);
  box-shadow: var(--shadow);
}
.option {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto auto;
  align-items: center;
  gap: 10px;
  min-height: 40px;
  padding: 0 10px;
  border-radius: var(--radius-s);
  cursor: pointer;
}
.option[aria-selected='true'] {
  background: var(--selection-soft);
}
.olabel {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.ohint,
.okind {
  color: var(--ink-muted);
  font-size: var(--t-xs);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 16ch;
}
.chosen {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
}
.tchip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 34px;
  padding: 0 4px 0 12px;
  border-radius: var(--radius-pill);
  background: var(--chosen);
  color: var(--chosen-ink);
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  max-width: 100%;
}
.tchip span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tremove {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border: 0;
  border-radius: var(--radius-dot);
  background: none;
  color: inherit;
}
.tremove:hover {
  background: color-mix(in oklab, currentColor 15%, transparent);
}
@media (max-width: 520px) {
  .ohint {
    display: none;
  }
  .option {
    grid-template-columns: auto minmax(0, 1fr) auto;
  }
}
</style>
