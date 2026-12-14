<script setup lang="ts">
// The far section of the coming-up card: the big things further out as tiles, grouped by
// when, each saying how far away it is. Longer events get bigger tiles.
import { computed } from 'vue'
import { t } from '@/i18n'
import type { CalEvent } from '../../calendar/events'
import { bandTitle, bands, lengthText, untilText, weight } from '../../calendar/comingUp'
import { datesText } from '../../calendar/format'
import type { DayKey, Weekday } from '../../calendar/time'

const props = defineProps<{ events: CalEvent[]; today: DayKey; first: Weekday; loc: string; colorOf: (cal: string) => string }>()
const emit = defineEmits<{ open: [CalEvent] }>()
const groups = computed(() => bands(props.events, props.today, props.first))
</script>

<template>
  <div class="far">
    <section v-for="g in groups" :key="g.band.kind === 'month' ? g.band.month : g.band.kind">
      <h4>{{ bandTitle(g.band, loc) }}</h4>
      <div class="tiles">
        <button v-for="e in g.events" :key="e.key" type="button" class="cal-ev tile" :class="`w${weight(e)}`" :style="{ '--cal': colorOf(e.cal) }" @click="emit('open', e)">
          <span class="away">{{ untilText(e.startDay, today) }}</span>
          <span class="title">{{ e.summary || t('cal.untitled') }}</span>
          <span class="meta">{{ datesText(e, loc) }} · {{ lengthText(e) }}</span>
        </button>
      </div>
    </section>
  </div>
</template>

<style scoped>
.far {
  display: grid;
  gap: 14px;
}
h4 {
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  padding-bottom: 6px;
}
.tiles {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 11rem), 1fr));
  grid-auto-flow: dense;
  gap: 8px;
}
.tile {
  display: grid;
  align-content: start;
  gap: 4px;
  padding: 10px 12px;
  min-height: 5.5rem;
  border-radius: var(--radius-m);
  background: color-mix(in srgb, var(--cal) 14%, var(--surface-2));
  box-shadow: inset 4px 0 0 var(--cal);
}
.away {
  font-weight: var(--weight-strong);
  color: var(--cal);
  font-size: var(--t-s);
}
.title {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: var(--t-m);
  line-height: 1.15;
  overflow-wrap: anywhere;
}
.meta {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.w1 .title {
  font-size: var(--t-s);
}
.w3,
.w4 {
  grid-column: span 2;
}
.w3 .title {
  font-size: clamp(var(--t-m), 3.4cqi, 1.8rem);
}
.w4 {
  min-height: 8rem;
  background: color-mix(in srgb, var(--cal) 24%, var(--surface-2));
}
.w4 .title {
  font-size: clamp(1.3rem, 4.6cqi, 2.6rem);
}
.w4 .away {
  font-size: var(--t-m);
}
@container (max-width: 380px) {
  .w3,
  .w4 {
    grid-column: auto;
  }
}
</style>
