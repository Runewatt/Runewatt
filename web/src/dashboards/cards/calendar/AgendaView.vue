<script setup lang="ts">
// The list view: the days that have something on, each with its events in order: all-day
// and multi-day ones first, then by time. Finished events today are dimmed.
import { computed } from 'vue'
import { t } from '@/i18n'
import { isBar, spanDays, type CalEvent } from '../../calendar/events'
import { dayText, timeText } from '../../calendar/format'
import { dayAgenda } from '../../calendar/layout'
import { addDays, daysBetween, type DayKey } from '../../calendar/time'

const props = defineProps<{ days: DayKey[]; events: CalEvent[]; today: DayKey; now: number; loc: string; zone: string; colorOf: (cal: string) => string }>()
const emit = defineEmits<{ open: [CalEvent] }>()

const groups = computed(() => props.days.map((k) => ({ k, events: dayAgenda(props.events, k) })).filter((g) => g.events.length))
function heading(k: DayKey): string {
  const date = dayText(k, props.loc, { weekday: 'long', month: 'long', day: 'numeric' })
  if (k === props.today) return t('cal.today_is', { date })
  if (k === addDays(props.today, 1)) return t('cal.tomorrow_is', { date })
  return date
}
function when(e: CalEvent, k: DayKey): string {
  if (isBar(e)) return spanDays(e) > 1 ? t('cal.day_of', { n: daysBetween(e.startDay, k) + 1, count: spanDays(e) }) : t('cal.all_day')
  const start = e.startDay < k ? t('cal.continues') : timeText(e.start, props.zone, props.loc)
  return e.end > e.start ? `${start} – ${timeText(e.end, props.zone, props.loc)}` : start
}
</script>

<template>
  <div class="agenda">
    <section v-for="g in groups" :key="g.k" class="day" :class="{ today: g.k === today }">
      <h4>{{ heading(g.k) }}</h4>
      <ul>
        <li v-for="e in g.events" :key="e.key">
          <button type="button" class="cal-ev row" :class="{ 'cal-past': e.end <= now }" :style="{ '--cal': colorOf(e.cal) }" @click="emit('open', e)">
            <span class="cal-dot" aria-hidden="true" />
            <span class="cal-time when">{{ when(e, g.k) }}</span>
            <span class="what">
              <span class="cal-name">{{ e.summary || t('cal.untitled') }}</span>
              <span v-if="e.location" class="cal-name loc">{{ e.location }}</span>
            </span>
          </button>
        </li>
      </ul>
    </section>
    <p v-if="!groups.length" class="dcard-state empty">{{ t('cal.nothing', { count: days.length }) }}</p>
  </div>
</template>

<style scoped>
.agenda {
  flex: 1;
  min-height: 0;
  overflow: auto;
  display: grid;
  align-content: start;
  gap: 14px;
}
h4 {
  font-size: var(--t-s);
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  padding-bottom: 4px;
}
.today h4 {
  color: var(--accent);
}
ul {
  list-style: none;
  display: grid;
  gap: 2px;
}
.row {
  width: 100%;
  min-height: 44px;
  padding: 4px 8px;
  gap: 10px;
  font-size: var(--t-s);
}
.row:hover {
  background: var(--surface-2);
}
.when {
  width: 9.5em;
  font-size: var(--t-xs);
}
.what {
  display: grid;
  min-width: 0;
}
.loc {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.empty {
  align-self: center;
  text-align: center;
}
@container (max-width: 420px) {
  .when {
    width: 6.5em;
  }
}
</style>
