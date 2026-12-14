<script setup lang="ts">
// The top of the coming-up card: what's on now, how far through it is and how long is left,
// and what's next with a countdown. Big and plain, to be read from across a room.
import { computed } from 'vue'
import { t } from '@/i18n'
import type { CalEvent } from '../../calendar/events'
import { countdownText, durationText, progress } from '../../calendar/comingUp'
import { dayText, timeText } from '../../calendar/format'
import { addDays, type DayKey } from '../../calendar/time'

const props = defineProps<{ current: CalEvent[]; next: CalEvent | null; now: number; today: DayKey; loc: string; zone: string; colorOf: (cal: string) => string }>()
const emit = defineEmits<{ open: [CalEvent] }>()

const main = computed(() => props.current[0] ?? null)
const nextWhen = computed(() => {
  const n = props.next
  if (!n) return ''
  const time = timeText(n.start, props.zone, props.loc)
  if (n.startDay === props.today) return time
  if (n.startDay === addDays(props.today, 1)) return t('cu.tomorrow_at', { time })
  return t('cu.day_at', { day: dayText(n.startDay, props.loc, { weekday: 'long' }), time })
})
</script>

<template>
  <div class="hero">
    <button v-if="main" type="button" class="cal-ev slot on" :style="{ '--cal': colorOf(main.cal) }" @click="emit('open', main)">
      <span class="tag">{{ t('cu.now_label') }}</span>
      <span class="title">{{ main.summary || t('cal.untitled') }}</span>
      <span
        class="track"
        role="progressbar"
        :aria-label="t('cu.progress')"
        aria-valuemin="0"
        aria-valuemax="100"
        :aria-valuenow="Math.round(progress(main, now) * 100)"
      >
        <span class="fill" :style="{ width: `${progress(main, now) * 100}%` }" />
      </span>
      <span class="sub">{{ t('cu.left', { time: durationText(Math.ceil((main.end - now) / 60_000) * 60_000) }) }} · {{ t('cu.until', { time: timeText(main.end, zone, loc) }) }}</span>
      <span v-if="current.length > 1" class="also">{{ t('cu.also_now', { count: current.length - 1 }) }}</span>
    </button>
    <button v-if="next" type="button" class="cal-ev slot" :style="{ '--cal': colorOf(next.cal) }" @click="emit('open', next)">
      <span class="tag">{{ t('cu.next_label') }}</span>
      <span class="countdown">{{ countdownText(now, next.start) }}</span>
      <span class="title">{{ next.summary || t('cal.untitled') }}</span>
      <span class="sub">{{ nextWhen }}</span>
    </button>
    <p v-if="!main && !next" class="slot calm">{{ t('cu.clear') }}</p>
  </div>
</template>

<style scoped>
.hero {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 15rem), 1fr));
  gap: 10px;
}
.slot {
  display: grid;
  align-content: start;
  gap: 4px;
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--surface-2);
  box-shadow: inset 4px 0 0 var(--cal, var(--accent));
}
.slot.on {
  background: color-mix(in srgb, var(--cal) 16%, var(--surface-2));
}
.tag {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  text-transform: uppercase;
  letter-spacing: 0.06em;
  color: var(--ink-muted);
}
.title {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: clamp(var(--t-m), 4.4cqi, 2.4rem);
  line-height: 1.15;
  overflow-wrap: anywhere;
}
.countdown {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: clamp(1.4rem, 6cqi, 3.2rem);
  line-height: 1.05;
  color: var(--cal);
  font-variant-numeric: tabular-nums;
}
.sub,
.also {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
.track {
  display: block;
  height: 8px;
  margin: 4px 0 2px;
  border-radius: var(--radius-pill);
  background: color-mix(in srgb, var(--ink) 12%, transparent);
  overflow: hidden;
}
.fill {
  display: block;
  height: 100%;
  border-radius: inherit;
  background: var(--cal);
  transition: width 600ms ease;
}
@media (prefers-reduced-motion: reduce) {
  .fill {
    transition: none;
  }
}
.calm {
  color: var(--ink-muted);
  font-size: var(--t-m);
  box-shadow: none;
}
</style>
