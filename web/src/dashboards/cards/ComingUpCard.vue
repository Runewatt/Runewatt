<script setup lang="ts">
// "Coming up": the week ahead day by day, with now, next and the free time between events,
// then the big things further out as tiles. The further away something is, the bigger it has
// to be to show (calendar/comingUp.ts). The week is read every few minutes; the long window
// once an hour, or when a calendar changes.
import { computed, onBeforeUnmount, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { calendarColor, type CalEvent } from '../calendar/events'
import { THRESHOLDS, durationText, nowAndNext, significant, withGaps } from '../calendar/comingUp'
import { useCalendarFeed } from '../calendar/feed'
import { dayText, timeText, useCalendarLocale } from '../calendar/format'
import { dayAgenda } from '../calendar/layout'
import { HOUR, addDays, dayKey, knownZone, startOfDay, type DayKey } from '../calendar/time'
import NowNext from './calendar/NowNext.vue'
import FarTiles from './calendar/FarTiles.vue'
import EventSheet from './calendar/EventSheet.vue'

/** The most tiles Further out shows; the rest are counted. */
const MAX_FURTHER = 12

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ids = computed(() => (props.card.entities ?? []).filter((id) => id.startsWith('calendar.')))
const opts = computed(() => props.card.options ?? {})
const days = computed(() => Math.min(14, Math.max(3, opts.value.days ?? 7)))
const months = computed(() => Math.min(12, Math.max(1, opts.value.months ?? 6)))
const rules = computed(() => ({ ...THRESHOLDS, weekDays: days.value, longHours: opts.value.long_hours ?? THRESHOLDS.longHours }))
const { loc, first } = useCalendarLocale(() => undefined)
const zone = computed(() => knownZone(hass.config?.time_zone))

// Every minute: now, next, countdowns and progress.
const now = ref(Date.now())
const tick = setInterval(() => (now.value = Date.now()), 60_000)
onBeforeUnmount(() => clearInterval(tick))
const today = computed(() => dayKey(now.value, zone.value))
const weekEnd = computed(() => addDays(today.value, days.value))

const near = useCalendarFeed(
  () => ids.value,
  () => ({ start: startOfDay(today.value, zone.value), end: startOfDay(weekEnd.value, zone.value) }),
  5 * 60_000,
)
const far = useCalendarFeed(
  () => ids.value,
  () => ({ start: startOfDay(weekEnd.value, zone.value), end: startOfDay(addDays(today.value, Math.min(366, Math.round(months.value * 30.44))), zone.value) }),
  60 * 60_000,
  60 * 60_000,
)

const colorOf = (cal: string) => calendarColor(Math.max(0, ids.value.indexOf(cal)), opts.value.colors)
const todays = computed(() => dayAgenda(near.events.value, today.value))
const hero = computed(() => nowAndNext(near.events.value, now.value))
const later = computed(() =>
  Array.from({ length: days.value - 1 }, (_, i) => {
    const k = addDays(today.value, i + 1)
    const list = dayAgenda(near.events.value, k)
    return { k, items: withGaps(list, startOfDay(k, zone.value), startOfDay(addDays(k, 1), zone.value)) }
  }),
)
const todayItems = computed(() => withGaps(todays.value, now.value, startOfDay(addDays(today.value, 1), zone.value)))
// An all-day run that the week already shows (a break that starts this week) isn't a new tile.
const continues = (e: CalEvent) => e.allDay && near.events.value.some((n) => n.allDay && n.cal === e.cal && n.summary === e.summary && n.endDay >= e.startDay)
const further = computed(() => far.events.value.filter((e) => e.startDay >= weekEnd.value && significant(e, today.value, rules.value) && !continues(e)))
// A card many screens tall is hard to read and can stop some browsers painting the page.
const bigOnes = computed(() => further.value.slice(0, MAX_FURTHER))
const moreFurther = computed(() => further.value.length - bigOnes.value.length)

function dayName(k: DayKey): string {
  if (k === addDays(today.value, 1)) return t('cu.tomorrow')
  return dayText(k, loc.value, { weekday: 'long', day: 'numeric' })
}
const when = (e: CalEvent) => (e.allDay || e.end - e.start >= 24 * HOUR ? t('cal.all_day') : timeText(e.start, zone.value, loc.value))
const unavailable = computed(() => [...new Set([...near.unavailable.value, ...far.unavailable.value])].map((id) => (hass.entities[id] ? entityName(hass.entities[id]!) : id)))
const selected = ref<CalEvent | null>(null)
</script>

<template>
  <div class="dcard coming" :aria-busy="near.status.value === 'loading'">
    <div v-if="!ids.length" class="dcard-missing">
      <Icon name="calendar" :size="26" />
      <span>{{ t('cal.no_calendars') }}</span>
    </div>
    <template v-else>
      <span class="dcard-title">{{ card.title || t('ct.coming-up') }}</span>
      <p v-if="near.status.value === 'failed'" class="note">{{ t('cal.failed') }}</p>
      <p v-else-if="unavailable.length" class="note">{{ t('cal.unavailable', { names: unavailable.join(', ') }) }}</p>

      <NowNext :current="hero.current" :next="hero.next" :now="now" :today="today" :loc="loc" :zone="zone" :color-of="colorOf" @open="selected = $event" />

      <section class="week" :aria-label="t('cu.week')">
        <div class="day today">
          <h4>{{ t('cu.today') }}</h4>
          <ol v-if="todayItems.length">
            <li v-for="(it, i) in todayItems" :key="it.kind === 'event' ? it.e.key : `free-${i}`">
              <button v-if="it.kind === 'event'" type="button" class="cal-ev item" :class="{ 'cal-past': it.e.end <= now }" :style="{ '--cal': colorOf(it.e.cal) }" @click="selected = it.e">
                <span class="cal-dot" aria-hidden="true" />
                <span class="cal-time">{{ when(it.e) }}</span>
                <span class="cal-name">{{ it.e.summary || t('cal.untitled') }}</span>
              </button>
              <span v-else class="free">{{ t('cu.free', { time: durationText(it.gap.end - it.gap.start) }) }}</span>
            </li>
          </ol>
          <p v-else class="quiet">{{ t('cu.nothing_day') }}</p>
        </div>
        <div v-for="d in later" :key="d.k" class="day">
          <h4>{{ dayName(d.k) }}</h4>
          <ol v-if="d.items.length">
            <li v-for="(it, i) in d.items" :key="it.kind === 'event' ? it.e.key : `free-${i}`">
              <button v-if="it.kind === 'event'" type="button" class="cal-ev item" :style="{ '--cal': colorOf(it.e.cal) }" @click="selected = it.e">
                <span class="cal-dot" aria-hidden="true" />
                <span class="cal-time">{{ when(it.e) }}</span>
                <span class="cal-name">{{ it.e.summary || t('cal.untitled') }}</span>
              </button>
              <span v-else class="free">{{ t('cu.free', { time: durationText(it.gap.end - it.gap.start) }) }}</span>
            </li>
          </ol>
          <p v-else class="quiet">{{ t('cu.nothing_day') }}</p>
        </div>
      </section>

      <section class="beyond" :aria-label="t('cu.further')">
        <h3>{{ t('cu.further') }}</h3>
        <template v-if="bigOnes.length">
          <FarTiles :events="bigOnes" :today="today" :first="first" :loc="loc" :color-of="colorOf" @open="selected = $event" />
          <p v-if="moreFurther" class="quiet">{{ t('cu.more_further', { count: moreFurther }) }}</p>
        </template>
        <p v-else-if="far.status.value === 'ready'" class="quiet">{{ t('cu.nothing_further', { count: months }) }}</p>
      </section>
    </template>
    <EventSheet :event="selected" :color="selected ? colorOf(selected.cal) : ''" :zone="zone" :loc="loc" @close="selected = null" />
  </div>
</template>

<style src="./card.css"></style>
<style src="./calendar/calendar.css"></style>
<style scoped>
.coming {
  gap: 14px;
  overflow: auto;
  container-type: inline-size;
}
.note {
  font-size: var(--t-xs);
  color: var(--warn, var(--ink-muted));
}
.week {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 12rem), 1fr));
  gap: 12px 16px;
}
.day h4 {
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  padding-bottom: 4px;
  border-bottom: 1px solid var(--line);
  margin-bottom: 4px;
}
.day.today h4 {
  color: var(--accent);
}
ol {
  list-style: none;
  display: grid;
  gap: 1px;
}
.item {
  width: 100%;
  min-height: 34px;
  padding: 2px 4px;
  gap: 8px;
  font-size: var(--t-s);
}
.item:hover {
  background: var(--surface-2);
}
.free {
  display: block;
  padding: 1px 4px 1px 18px;
  font-size: var(--t-xs);
  color: var(--ink-muted);
  font-style: italic;
}
.quiet {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.beyond h3 {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: var(--t-m);
  padding-bottom: 8px;
}
</style>
