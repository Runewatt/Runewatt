<script setup lang="ts">
// A calendar for wall screens and phones: month, week, day or list of several calendars, each
// in its own color, in the home's time zone (docs/dashboards.md). Reads only the visible range.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { t, type Key } from '@/i18n'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { calendarColor, touching, type CalEvent } from '../calendar/events'
import { useCalendarFeed } from '../calendar/feed'
import { dayText, useCalendarLocale } from '../calendar/format'
import { VIEWS, monthWeeks, step, viewRange, type View } from '../calendar/layout'
import { addDays, dayKey, knownZone, startOfDay, type DayKey } from '../calendar/time'
import MonthView from './calendar/MonthView.vue'
import TimeGrid from './calendar/TimeGrid.vue'
import AgendaView from './calendar/AgendaView.vue'
import EventSheet from './calendar/EventSheet.vue'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ids = computed(() => (props.card.entities ?? []).filter((id) => id.startsWith('calendar.')))
const opts = computed(() => props.card.options ?? {})
const { loc, first } = useCalendarLocale(() => opts.value.week_start)
const zone = computed(() => knownZone(hass.config?.time_zone))

const view = ref<View>(opts.value.view ?? 'week')
watch(() => opts.value.view, (v) => (view.value = v ?? 'week'))

// Seven columns of times don't fit a phone (each day is a sliver, every event a few letters):
// a card narrower than this shows its week as the list of that week's days instead.
const WEEK_GRID_MIN = 520
const root = ref<HTMLElement | null>(null)
const narrow = ref(false)
let ro: ResizeObserver | null = null
onMounted(() => {
  if (!root.value || typeof ResizeObserver === 'undefined') return
  ro = new ResizeObserver(([e]) => (narrow.value = e!.contentRect.width < WEEK_GRID_MIN))
  ro.observe(root.value)
})
onBeforeUnmount(() => ro?.disconnect())
const weekAsList = computed(() => view.value === 'week' && narrow.value)

// The clock moves the now line and, at midnight, today.
const now = ref(Date.now())
const tick = setInterval(() => (now.value = Date.now()), 30_000)
onBeforeUnmount(() => clearInterval(tick))
const today = computed(() => dayKey(now.value, zone.value))
// Null follows today; a day once the person has moved away from it.
const picked = ref<DayKey | null>(null)
const anchor = computed(() => picked.value ?? today.value)
const range = computed(() => viewRange(view.value, anchor.value, first.value))
const days = computed(() => Array.from({ length: range.value.days }, (_, i) => addDays(range.value.first, i)))

const feed = useCalendarFeed(
  () => ids.value,
  () => ({ start: startOfDay(range.value.first, zone.value), end: startOfDay(addDays(range.value.first, range.value.days), zone.value) }),
  5 * 60_000,
)
const shown = computed(() => touching(feed.events.value, range.value.first, range.value.days))
const colorOf = (cal: string) => calendarColor(Math.max(0, ids.value.indexOf(cal)), opts.value.colors)
const calName = (id: string) => (hass.entities[id] ? entityName(hass.entities[id]!) : id)

function go(dir: -1 | 1) {
  picked.value = step(view.value, anchor.value, dir)
}
function goToday() {
  picked.value = null
}
function openDay(k: DayKey) {
  picked.value = k === today.value ? null : k
  view.value = 'day'
}

const label = computed(() => {
  const l = loc.value
  const r = range.value
  if (view.value === 'month') return dayText(`${anchor.value.slice(0, 7)}-15`, l, { month: 'long', year: 'numeric' })
  if (view.value === 'day') return dayText(anchor.value, l, { weekday: 'long', month: 'long', day: 'numeric' })
  const last = addDays(r.first, r.days - 1)
  const f = new Intl.DateTimeFormat(l, { month: 'short', day: 'numeric', year: 'numeric', timeZone: 'UTC' })
  const noon = (k: DayKey) => Date.parse(`${k}T12:00:00Z`)
  return f.formatRange(noon(r.first), noon(last))
})
const isNow = computed(() => days.value.includes(today.value) && (view.value !== 'month' || anchor.value.slice(0, 7) === today.value.slice(0, 7)))

const selected = ref<CalEvent | null>(null)
const busy = computed(() => feed.status.value === 'loading')
</script>

<template>
  <div ref="root" class="dcard calendar" :aria-busy="busy">
    <div v-if="!ids.length" class="dcard-missing">
      <Icon name="calendar" :size="26" />
      <span>{{ t('cal.no_calendars') }}</span>
    </div>
    <template v-else>
      <header class="bar">
        <div class="where">
          <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
          <h3 class="range" aria-live="polite">{{ label }}</h3>
        </div>
        <div class="nav">
          <button type="button" class="nb" :aria-label="t('cal.previous')" @click="go(-1)"><Icon name="chevron" :size="18" class="flip" /></button>
          <button type="button" class="nb today" :disabled="isNow && !picked" @click="goToday">{{ t('cal.today') }}</button>
          <button type="button" class="nb" :aria-label="t('cal.next')" @click="go(1)"><Icon name="chevron" :size="18" /></button>
        </div>
        <div class="views" role="group" :aria-label="t('cal.view')">
          <button v-for="v in VIEWS" :key="v" type="button" class="vb" :aria-pressed="view === v" @click="view = v">{{ t(`cal.view_${v}` as Key) }}</button>
        </div>
      </header>

      <p v-if="feed.status.value === 'failed'" class="note">{{ t('cal.failed') }}</p>
      <p v-else-if="feed.unavailable.value.length" class="note">{{ t('cal.unavailable', { names: feed.unavailable.value.map(calName).join(', ') }) }}</p>

      <MonthView
        v-if="view === 'month'"
        :weeks="monthWeeks(anchor, first)"
        :month="anchor.slice(0, 7)"
        :events="shown"
        :today="today"
        :loc="loc"
        :zone="zone"
        :color-of="colorOf"
        @open="selected = $event"
        @day="openDay"
      />
      <TimeGrid
        v-else-if="(view === 'week' && !weekAsList) || view === 'day'"
        :days="days"
        :events="shown"
        :today="today"
        :now="now"
        :loc="loc"
        :zone="zone"
        :day-start="opts.day_start ?? 7"
        :day-end="opts.day_end ?? 22"
        :color-of="colorOf"
        @open="selected = $event"
        @day="openDay"
      />
      <AgendaView v-else :days="days" :events="shown" :today="today" :now="now" :loc="loc" :zone="zone" :color-of="colorOf" @open="selected = $event" />

      <ul v-if="ids.length > 1" class="legend" :aria-label="t('cal.calendars')">
        <li v-for="id in ids" :key="id"><span class="dot" :style="{ background: colorOf(id) }" aria-hidden="true" />{{ calName(id) }}</li>
      </ul>
    </template>
    <EventSheet :event="selected" :color="selected ? colorOf(selected.cal) : ''" :zone="zone" :loc="loc" @close="selected = null" />
  </div>
</template>

<style src="./card.css"></style>
<style src="./calendar/calendar.css"></style>
<style scoped>
.calendar {
  gap: 8px;
  container-type: inline-size;
}
.bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px 12px;
}
.where {
  display: grid;
  flex: 1 1 12rem;
  min-width: 0;
}
.range {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: clamp(var(--t-m), 3.2cqi, 2rem);
  line-height: 1.15;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.nav,
.views {
  display: flex;
  gap: 4px;
}
.views {
  padding: 3px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
}
.nb,
.vb {
  min-height: 36px;
  min-width: 36px;
  padding: 0 12px;
  border-radius: var(--radius-pill);
  font-size: var(--t-s);
  color: var(--ink);
  display: inline-grid;
  place-items: center;
}
.nb {
  background: var(--surface-2);
  padding: 0 8px;
}
.nb.today {
  padding: 0 14px;
  font-weight: var(--weight-strong);
}
.nb:disabled {
  opacity: 0.55;
}
.vb[aria-pressed='true'] {
  background: var(--surface);
  box-shadow: var(--elev-1);
  font-weight: var(--weight-strong);
}
.flip {
  transform: scaleX(-1);
}
.note {
  font-size: var(--t-xs);
  color: var(--warn, var(--ink-muted));
}
.legend {
  list-style: none;
  display: flex;
  flex-wrap: wrap;
  gap: 4px 14px;
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.legend li {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.legend .dot {
  width: 10px;
  height: 10px;
  border-radius: 50%;
}
@container (max-width: 520px) {
  .views {
    order: 3;
    width: 100%;
    justify-content: space-between;
  }
  .vb {
    flex: 1;
    padding: 0 6px;
  }
}
</style>
