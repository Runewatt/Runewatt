<script setup lang="ts">
// The week and day views: all-day and multi-day bars on top, timed events placed by time in
// each day's column, side by side where they overlap, and a line at now. The hours shown
// are the card's day, widened to whatever is on screen, and fill the card's height.
import { computed } from 'vue'
import { t } from '@/i18n'
import type { CalEvent } from '../../calendar/events'
import { dayText, hourText, timeText } from '../../calendar/format'
import { barLanes, hiddenPerDay, hourWindow, nowMinutes, placeDay } from '../../calendar/layout'
import { parseKey, type DayKey } from '../../calendar/time'

const props = defineProps<{ days: DayKey[]; events: CalEvent[]; today: DayKey; now: number; loc: string; zone: string; dayStart: number; dayEnd: number; colorOf: (cal: string) => string }>()
const emit = defineEmits<{ open: [CalEvent]; day: [DayKey] }>()
/** All-day lanes shown before "+N more". */
const LANES = 3

const bars = computed(() => barLanes(props.events, props.days[0]!, props.days.length))
const fit = computed(() => (hiddenPerDay(bars.value, props.days.length, LANES).some((n) => n > 0) ? LANES - 1 : LANES))
const shownBars = computed(() => bars.value.filter((b) => b.lane < fit.value))
const hidden = computed(() => hiddenPerDay(bars.value, props.days.length, fit.value))
const laneCount = computed(() => Math.min(LANES, Math.max(0, ...bars.value.map((b) => b.lane + 1))))

const columns = computed(() => props.days.map((k) => ({ k, placed: placeDay(props.events, k, props.zone), now: nowMinutes(props.now, k, props.zone) })))
const win = computed(() => hourWindow(columns.value.flatMap((c) => c.placed), props.dayStart, props.dayEnd))
const span = computed(() => (win.value[1] - win.value[0]) * 60)
const pct = (minutes: number) => `${((minutes - win.value[0] * 60) / span.value) * 100}%`
const hours = computed(() => Array.from({ length: win.value[1] - win.value[0] }, (_, i) => win.value[0] + i))
const single = computed(() => props.days.length === 1)
</script>

<template>
  <div class="grid" :class="{ single }" :style="{ '--n': days.length }">
    <div class="heads">
      <span class="gutter" />
      <button v-for="k in days" :key="k" type="button" class="head" :class="{ today: k === today }" :disabled="single" @click="emit('day', k)">
        <span class="wd">{{ dayText(k, loc, { weekday: single ? 'long' : 'short' }) }}</span>
        <span class="dn" :class="{ 'cal-today-mark': k === today }">{{ parseKey(k)[2] }}</span>
      </button>
    </div>

    <div v-if="laneCount" class="allday" :style="{ '--lanes': laneCount }">
      <span class="gutter label">{{ t('cal.all_day') }}</span>
      <div class="lanes">
        <button
          v-for="b in shownBars"
          :key="b.e.key"
          type="button"
          class="cal-ev cal-fill bar"
          :class="{ from: b.fromBefore, on: b.goesOn }"
          :style="{ '--cal': colorOf(b.e.cal), left: `calc(${(b.col / days.length) * 100}% + 2px)`, width: `calc(${(b.span / days.length) * 100}% - 4px)`, top: `calc(${b.lane} * var(--lane))` }"
          @click="emit('open', b.e)"
        >
          <span class="cal-name">{{ b.e.summary || t('cal.untitled') }}</span>
        </button>
        <template v-for="(n, i) in hidden" :key="`more-${i}`">
          <button v-if="n" type="button" class="more" :style="{ left: `calc(${(i / days.length) * 100}% + 2px)`, top: `calc(${fit} * var(--lane))` }" @click="emit('day', days[i]!)">
            {{ t('cal.more', { count: n }) }}
          </button>
        </template>
      </div>
    </div>

    <div class="body" :style="{ '--hours': hours.length }">
      <div class="gutter hours" aria-hidden="true">
        <span v-for="h in hours" :key="h" :style="{ top: pct(h * 60) }">{{ hourText(h, loc) }}</span>
      </div>
      <div v-for="c in columns" :key="c.k" class="col" :class="{ today: c.k === today }">
        <span v-for="h in hours" :key="h" class="line" :style="{ top: pct(h * 60) }" aria-hidden="true" />
        <button
          v-for="p in c.placed"
          :key="p.e.key"
          type="button"
          class="cal-ev cal-fill timed"
          :class="{ 'cal-past': p.e.end <= now, from: p.fromBefore, on: p.goesOn }"
          :style="{ '--cal': colorOf(p.e.cal), top: pct(p.top), height: `calc(${((p.bottom - p.top) / span) * 100}% - 2px)`, left: `${(p.col / p.cols) * 100}%`, width: `calc(${100 / p.cols}% - 3px)` }"
          @click="emit('open', p.e)"
        >
          <span class="cal-name">{{ p.e.summary || t('cal.untitled') }}</span>
          <span class="cal-time">{{ timeText(p.e.start, zone, loc) }}</span>
        </button>
        <span v-if="c.now !== null && c.now >= win[0] * 60 && c.now <= win[1] * 60" class="now" :style="{ top: pct(c.now) }" role="img" :aria-label="t('cal.now_at', { time: timeText(now, zone, loc) })" />
      </div>
    </div>
  </div>
</template>

<style scoped>
.grid {
  --gutter: 3.6em;
  --lane: 1.75em;
  flex: 1;
  display: flex;
  flex-direction: column;
  min-height: 0;
  font-size: var(--t-xs);
}
@container (min-width: 900px) {
  .grid {
    font-size: var(--t-s);
  }
}
.heads,
.allday,
.body {
  display: grid;
  grid-template-columns: var(--gutter) repeat(var(--n), minmax(0, 1fr));
}
.allday {
  grid-template-columns: var(--gutter) 1fr;
  border-bottom: 1px solid var(--line);
  padding-bottom: 4px;
}
.head {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 2px;
  padding: 2px 0 6px;
  color: var(--ink-muted);
}
.single .head {
  flex-direction: row;
  justify-content: flex-start;
  gap: 8px;
}
.head:disabled {
  cursor: default;
}
.head.today {
  color: var(--ink);
}
.dn {
  display: inline-grid;
  place-items: center;
  min-width: 1.9em;
  height: 1.9em;
  padding: 0 4px;
  font-size: 1.15em;
  font-weight: var(--weight-strong);
  color: var(--ink);
  font-variant-numeric: tabular-nums;
}
.label {
  color: var(--ink-muted);
  align-self: center;
  font-size: 0.9em;
}
.lanes {
  position: relative;
  height: calc(var(--lanes) * var(--lane));
}
.bar,
.more {
  position: absolute;
  height: calc(var(--lane) - 3px);
  padding: 0 6px;
}
.bar.from {
  border-top-left-radius: 0;
  border-bottom-left-radius: 0;
}
.bar.on {
  border-top-right-radius: 0;
  border-bottom-right-radius: 0;
}
.more {
  width: calc(100% / var(--n) - 4px);
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  text-align: start;
}
.body {
  flex: 1;
  min-height: 12rem;
  position: relative;
  margin-top: 6px;
}
/* On a phone the card grows to give each hour room for an event's name and time, instead of
   squeezing the day into the card's height. */
@container (max-width: 520px) {
  .body {
    min-height: max(12rem, calc(var(--hours) * 3em));
  }
}
.hours {
  position: relative;
}
.hours span {
  position: absolute;
  right: 6px;
  transform: translateY(-50%);
  color: var(--ink-muted);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.hours span:first-child {
  transform: none;
}
.col {
  position: relative;
  border-left: 1px solid var(--line);
}
.col.today {
  background: color-mix(in srgb, var(--accent) 6%, transparent);
}
.line {
  position: absolute;
  left: 0;
  right: 0;
  border-top: 1px solid color-mix(in srgb, var(--line) 70%, transparent);
}
.timed {
  position: absolute;
  flex-direction: column;
  align-items: stretch;
  justify-content: flex-start;
  gap: 0;
  padding: 2px 6px;
  margin-left: 2px;
  line-height: 1.2;
}
.timed .cal-time {
  font-size: 0.9em;
}
.timed.from {
  border-top-left-radius: 0;
  border-top-right-radius: 0;
}
.timed.on {
  border-bottom-left-radius: 0;
  border-bottom-right-radius: 0;
}
.now {
  position: absolute;
  left: -1px;
  right: 0;
  height: 2px;
  background: var(--danger, #e5484d);
  z-index: 1;
  pointer-events: none;
}
.now::before {
  content: '';
  position: absolute;
  left: -5px;
  top: -4px;
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: inherit;
}
</style>
