<script setup lang="ts">
// The month: one row per week, all-day and multi-day events as bars across their days, timed
// ones as lines under them. As many lanes as the row's height holds, then "+N more", which
// opens that day.
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { t } from '@/i18n'
import { isBar, touching, type CalEvent } from '../../calendar/events'
import { timeText, dayText } from '../../calendar/format'
import { barLanes, hiddenPerDay } from '../../calendar/layout'
import { addDays, parseKey, type DayKey } from '../../calendar/time'

const props = defineProps<{ weeks: DayKey[]; month: string; events: CalEvent[]; today: DayKey; loc: string; zone: string; colorOf: (cal: string) => string }>()
const emit = defineEmits<{ open: [CalEvent]; day: [DayKey] }>()

// Lanes that fit, from the rows' height; positions are absolute, so this never feeds back.
const root = ref<HTMLElement | null>(null)
const rowHeight = ref(90)
const wide = ref(false)
// A phone-narrow month has no room for names: each day shows a dot per calendar with something
// on, and tapping it opens the day.
const narrow = ref(false)
let ro: ResizeObserver | null = null
onMounted(() => {
  if (typeof ResizeObserver === 'undefined' || !root.value) return
  ro = new ResizeObserver(() => {
    const row = root.value?.querySelector<HTMLElement>('.week')
    if (row) rowHeight.value = row.clientHeight
    wide.value = (root.value?.clientWidth ?? 0) >= 900
    narrow.value = (root.value?.clientWidth ?? 1000) < 520
  })
  ro.observe(root.value)
})
onBeforeUnmount(() => ro?.disconnect())
const laneH = computed(() => (wide.value ? 26 : 21))
const headH = computed(() => (wide.value ? 30 : 24))
const lanes = computed(() => Math.max(1, Math.floor((rowHeight.value - headH.value - 2) / laneH.value)))

const names = computed(() => Array.from({ length: 7 }, (_, i) => dayText(addDays(props.weeks[0]!, i), props.loc, { weekday: 'short' })))
const rows = computed(() =>
  props.weeks.map((first) => {
    const bars = barLanes(props.events, first, 7, true)
    // Keep a lane for "+N more" when anything doesn't fit.
    const fit = hiddenPerDay(bars, 7, lanes.value).some((n) => n > 0) ? Math.max(0, lanes.value - 1) : lanes.value
    return { first, days: Array.from({ length: 7 }, (_, i) => addDays(first, i)), bars: bars.filter((b) => b.lane < fit), hidden: hiddenPerDay(bars, 7, fit), fit }
  }),
)
const dayNum = (k: DayKey) => parseKey(k)[2]
/** The colors of the calendars with something on day `k`, at most four. */
const dots = (k: DayKey) => [...new Set(touching(props.events, k, 1).map((e) => props.colorOf(e.cal)))].slice(0, 4)
const fullDay = (k: DayKey) => dayText(k, props.loc, { weekday: 'long', month: 'long', day: 'numeric' })
</script>

<template>
  <div ref="root" class="month" :class="{ wide, narrow }" :style="{ '--lane': `${laneH}px`, '--head': `${headH}px` }">
    <div class="names" aria-hidden="true">
      <span v-for="n in names" :key="n">{{ n }}</span>
    </div>
    <div v-for="r in rows" :key="r.first" class="week">
      <button
        v-for="k in r.days"
        :key="k"
        type="button"
        class="cell"
        :class="{ out: k.slice(0, 7) !== month, today: k === today }"
        :aria-label="fullDay(k)"
        @click="emit('day', k)"
      >
        <span class="num" :class="{ 'cal-today-mark': k === today }">{{ dayNum(k) }}</span>
        <span v-if="narrow" class="dots" aria-hidden="true"><span v-for="c in dots(k)" :key="c" :style="{ background: c }" /></span>
      </button>
      <template v-if="!narrow">
      <button
        v-for="b in r.bars"
        :key="b.e.key"
        type="button"
        class="cal-ev item"
        :class="{ 'cal-fill': isBar(b.e), from: b.fromBefore, on: b.goesOn }"
        :style="{ '--cal': colorOf(b.e.cal), left: `calc(${(b.col / 7) * 100}% + 2px)`, width: `calc(${(b.span / 7) * 100}% - 4px)`, top: `calc(var(--head) + ${b.lane} * var(--lane))` }"
        @click="emit('open', b.e)"
      >
        <span v-if="!isBar(b.e)" class="cal-dot" aria-hidden="true" />
        <span v-if="!isBar(b.e)" class="cal-time">{{ timeText(b.e.start, zone, loc) }}</span>
        <span class="cal-name">{{ b.e.summary || t('cal.untitled') }}</span>
      </button>
      <template v-for="(n, i) in r.hidden" :key="`more-${i}`">
        <button
          v-if="n"
          type="button"
          class="more"
          :style="{ left: `calc(${(i / 7) * 100}% + 2px)`, top: `calc(var(--head) + ${r.fit} * var(--lane))` }"
          @click="emit('day', r.days[i]!)"
        >
          {{ t('cal.more', { count: n }) }}
        </button>
      </template>
      </template>
    </div>
  </div>
</template>

<style scoped>
.month {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-height: 0;
  font-size: var(--t-xs);
}
.month.wide {
  font-size: var(--t-s);
}
.names {
  display: grid;
  grid-template-columns: repeat(7, 1fr);
  color: var(--ink-muted);
  text-align: center;
  padding-bottom: 4px;
}
.week {
  position: relative;
  flex: 1;
  min-height: calc(var(--head) + 2 * var(--lane) + 2px);
  display: grid;
  grid-template-columns: repeat(7, 1fr);
  border-top: 1px solid var(--line, rgba(127, 127, 127, 0.25));
}
.cell {
  display: block;
  text-align: start;
  padding: 3px 4px;
  border-left: 1px solid var(--line, rgba(127, 127, 127, 0.25));
  min-width: 0;
}
.cell:first-child {
  border-left: 0;
}
.cell.out {
  background: color-mix(in srgb, var(--surface-2) 55%, transparent);
  color: var(--ink-muted);
}
.cell.today {
  background: color-mix(in srgb, var(--accent) 9%, transparent);
}
.num {
  display: inline-grid;
  place-items: center;
  min-width: 1.7em;
  height: 1.7em;
  padding: 0 4px;
  font-variant-numeric: tabular-nums;
  font-weight: var(--weight-strong);
}
.item {
  position: absolute;
  height: calc(var(--lane) - 3px);
  padding: 0 6px;
}
.item.from {
  border-top-left-radius: 0;
  border-bottom-left-radius: 0;
}
.item.on {
  border-top-right-radius: 0;
  border-bottom-right-radius: 0;
}
.more {
  position: absolute;
  width: calc(100% / 7 - 4px);
  height: calc(var(--lane) - 3px);
  padding: 0 6px;
  text-align: start;
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
}
.narrow .week {
  min-height: 3.4em;
}
.narrow .cell {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 2px;
  padding: 4px 0;
}
.dots {
  display: flex;
  gap: 3px;
  height: 6px;
}
.dots span {
  width: 6px;
  height: 6px;
  border-radius: 50%;
}
.more:hover,
.cell:hover {
  color: var(--ink);
}
</style>
