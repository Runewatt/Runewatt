<script setup lang="ts">
// Editor controls for the calendar and coming-up cards: the starting view, week start and
// hours for the calendar; how far ahead for coming-up; and a color for each calendar.
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { t as tr, type Key } from '@/i18n'
import type { Card, CardOptions } from './types'
import { calendarColor } from './calendar/events'
import { VIEWS } from './calendar/layout'
import { hourText, useCalendarLocale } from './calendar/format'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const opt = computed(() => (props.card.options ??= {}))
const ids = computed(() => props.card.entities ?? [])

function setOpt<K extends keyof CardOptions>(k: K, v: CardOptions[K] | undefined | '') {
  if (v === undefined || v === '' || (typeof v === 'number' && Number.isNaN(v))) delete opt.value[k]
  else opt.value[k] = v as never
}
// Colors are kept by calendar position. Slots before a picked one get the palette color they
// already showed; trailing palette colors are dropped, so "reset" leaves nothing behind.
function setColor(i: number, color: string | null) {
  const list = ids.value.map((_, j) => opt.value.colors?.[j] || calendarColor(j, undefined))
  list[i] = color ?? calendarColor(i, undefined)
  while (list.length && list[list.length - 1]!.toLowerCase() === calendarColor(list.length - 1, undefined).toLowerCase()) list.pop()
  setOpt('colors', list.length ? list : undefined)
}
const picked = (i: number) => !!opt.value.colors?.[i] && opt.value.colors[i]!.toLowerCase() !== calendarColor(i, undefined).toLowerCase()
const hours = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => from + i)
const { loc } = useCalendarLocale(() => undefined)
const hourLabel = (h: number) => hourText(h % 24, loc.value)
const nameOf = (id: string) => (hass.entities[id] ? entityName(hass.entities[id]!) : id)
</script>

<template>
  <template v-if="card.type === 'calendar'">
    <div class="row2">
      <label class="field">
        <span>{{ tr('ce.cal_view') }}</span>
        <select :value="opt.view ?? 'week'" class="input" @change="(e) => setOpt('view', (e.target as HTMLSelectElement).value as CardOptions['view'])">
          <option v-for="v in VIEWS" :key="v" :value="v">{{ tr(`cal.view_${v}` as Key) }}</option>
        </select>
      </label>
      <label class="field">
        <span>{{ tr('ce.week_start') }}</span>
        <select :value="opt.week_start ?? ''" class="input" @change="(e) => setOpt('week_start', (e.target as HTMLSelectElement).value as CardOptions['week_start'])">
          <option value="">{{ tr('ce.week_start_auto') }}</option>
          <option value="sunday">{{ tr('ce.sunday') }}</option>
          <option value="monday">{{ tr('ce.monday') }}</option>
          <option value="saturday">{{ tr('ce.saturday') }}</option>
        </select>
      </label>
    </div>
    <div class="row2">
      <label class="field">
        <span>{{ tr('ce.day_from') }}</span>
        <select :value="opt.day_start ?? 7" class="input" @change="(e) => setOpt('day_start', Number((e.target as HTMLSelectElement).value))">
          <option v-for="h in hours(0, 12)" :key="h" :value="h">{{ hourLabel(h) }}</option>
        </select>
      </label>
      <label class="field">
        <span>{{ tr('ce.day_to') }}</span>
        <select :value="opt.day_end ?? 22" class="input" @change="(e) => setOpt('day_end', Number((e.target as HTMLSelectElement).value))">
          <option v-for="h in hours(12, 24)" :key="h" :value="h">{{ hourLabel(h) }}</option>
        </select>
      </label>
    </div>
    <p class="hint">{{ tr('ce.day_hint') }}</p>
  </template>

  <template v-if="card.type === 'coming-up'">
    <div class="row2">
      <label class="field">
        <span>{{ tr('ce.days_ahead') }}</span>
        <select :value="opt.days ?? 7" class="input" @change="(e) => setOpt('days', Number((e.target as HTMLSelectElement).value))">
          <option v-for="n in hours(3, 14)" :key="n" :value="n">{{ tr('cs.days', { count: n }) }}</option>
        </select>
      </label>
      <label class="field">
        <span>{{ tr('ce.months_ahead') }}</span>
        <select :value="opt.months ?? 6" class="input" @change="(e) => setOpt('months', Number((e.target as HTMLSelectElement).value))">
          <option v-for="n in hours(1, 12)" :key="n" :value="n">{{ tr('ce.months', { count: n }) }}</option>
        </select>
      </label>
    </div>
    <label class="field">
      <span>{{ tr('ce.long_hours') }}</span>
      <select :value="opt.long_hours ?? 3" class="input" @change="(e) => setOpt('long_hours', Number((e.target as HTMLSelectElement).value))">
        <option v-for="n in hours(1, 12)" :key="n" :value="n">{{ tr('cs.hours', { count: n }) }}</option>
      </select>
    </label>
    <p class="hint">{{ tr('ce.far_hint') }}</p>
  </template>

  <fieldset v-if="ids.length" class="colors">
    <legend>{{ tr('ce.cal_colors') }}</legend>
    <div v-for="(id, i) in ids" :key="id" class="color">
      <input
        type="color"
        :value="calendarColor(i, opt.colors)"
        :aria-label="tr('ce.color_for', { name: nameOf(id) })"
        @change="(e) => setColor(i, (e.target as HTMLInputElement).value)"
      />
      <span class="name">{{ nameOf(id) }}</span>
      <button v-if="picked(i)" type="button" class="link" @click="setColor(i, null)">{{ tr('ce.reset_color') }}</button>
    </div>
  </fieldset>
</template>

<style scoped>
.row2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
  align-items: end;
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-xs);
  line-height: 1.4;
}
.colors {
  display: grid;
  gap: 6px;
  border: 0;
  padding: 0;
  margin: 0;
}
.colors legend {
  font-size: var(--t-s);
  padding-bottom: 6px;
}
.color {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 40px;
}
.color input {
  inline-size: 40px;
  block-size: 32px;
  padding: 0;
  border: var(--outline);
  border-radius: var(--radius-s, 6px);
  background: none;
}
.name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.link {
  color: var(--accent);
  font-size: var(--t-s);
}
</style>
