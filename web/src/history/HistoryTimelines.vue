<script setup lang="ts">
// The History page's on/off and state entities: one bar each across the window, colored by state
// (on, resting, missing, or another state). Rows are drawn only near the screen, so hundreds of
// entities stay quick.
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { stateLabel } from '@/utils/entity'
import { t } from '@/i18n'
import { chartTime } from '@/utils/chartText'
import VirtualList from '@/components/VirtualList.vue'
import { stateTone, timeTicks, type Range, type Segment } from './model'

export interface TimelineRow {
  id: string
  name: string
  segments: Segment[]
}

const props = defineProps<{ rows: TimelineRow[]; range: Range }>()
const emit = defineEmits<{ open: [string] }>()
const hass = useHass()

const span = computed(() => Math.max(1, props.range.end - props.range.start))
const pct = (t: number) => ((t - props.range.start) / span.value) * 100
const word = (id: string, v: string) => {
  const e = hass.entities[id]
  return e ? stateLabel({ ...e, state: v }) : v
}
const when = (s: Segment) => `${chartTime(s.from, span.value)} – ${chartTime(s.to, span.value)}`

const drawn = computed(() =>
  props.rows.map((r) => ({
    ...r,
    bars: r.segments.map((s) => {
      const tone = stateTone(hass.entities[r.id], s.v)
      const label = word(r.id, s.v)
      return { key: s.from, left: pct(s.from), width: Math.max(0.15, pct(s.to) - pct(s.from)), tone: tone.tone, color: tone.color, label, title: `${label} · ${when(s)}` }
    }),
  })),
)
/** Each row in words, for screen readers: its states in order (the most recent 12). */
const said = (r: (typeof drawn.value)[number]) =>
  r.bars.length ? `${r.name}: ${r.bars.slice(-12).map((b) => b.title).join(', ')}` : `${r.name}: ${t('hist.no_changes')}`

const ticks = computed(() => timeTicks(props.range, 640, 110).map((x) => ({ t: x, left: pct(x), label: chartTime(x, span.value) })))
const ROW = 40
</script>

<template>
  <div class="timelines">
    <div class="axis" aria-hidden="true">
      <span v-for="tk in ticks" :key="tk.t" :style="{ left: `${tk.left}%` }">{{ tk.label }}</span>
    </div>
    <VirtualList role="list" :aria-label="t('hist.states')" :items="drawn" :row-height="ROW" :key-of="(r) => r.id" row-role="listitem">
      <template #default="{ item: r }">
        <div class="trow" :data-testid="`history-timeline-${r.id}`">
          <button type="button" class="tname" :title="r.name" @click="emit('open', r.id)">{{ r.name }}</button>
          <div class="track" role="img" :aria-label="said(r)">
            <span
              v-for="b in r.bars"
              :key="b.key"
              class="seg"
              :class="b.tone"
              :style="{ left: `${b.left}%`, width: `${b.width}%`, background: b.color }"
              :title="b.title"
            ><i v-if="b.width > 9">{{ b.label }}</i></span>
          </div>
        </div>
      </template>
    </VirtualList>
  </div>
</template>

<style scoped>
.timelines {
  display: grid;
  gap: 4px;
}
.axis {
  position: relative;
  height: 18px;
  margin-left: calc(13rem + 12px);
  color: var(--ink-muted);
  font-size: 11px;
  font-variant-numeric: tabular-nums;
}
.axis span {
  position: absolute;
  transform: translateX(-50%);
  white-space: nowrap;
}
.trow {
  display: grid;
  grid-template-columns: 13rem minmax(0, 1fr);
  align-items: center;
  gap: 12px;
  height: 100%;
}
.tname {
  border: 0;
  background: none;
  padding: 0;
  text-align: start;
  color: var(--ink);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-height: 32px;
}
.tname:hover {
  text-decoration: underline;
}
.track {
  position: relative;
  height: 26px;
  border-radius: var(--radius-s);
  background: color-mix(in oklab, var(--ink) 4%, transparent);
  overflow: hidden;
}
.seg {
  position: absolute;
  top: 0;
  bottom: 0;
  display: flex;
  align-items: center;
  overflow: hidden;
  border-inline-end: 1px solid var(--surface-solid);
}
.seg i {
  font-style: normal;
  font-size: var(--t-xs);
  padding: 0 6px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  color: var(--ink);
}
.seg.on {
  background: var(--on);
}
.seg.on i {
  color: var(--on-ink, var(--ink));
}
.seg.rest {
  background: color-mix(in oklab, var(--ink) 14%, transparent);
}
.seg.gap {
  background: repeating-linear-gradient(135deg, transparent 0 4px, color-mix(in oklab, var(--ink) 14%, transparent) 4px 6px);
}
.seg.other {
  opacity: 0.75;
}
@media (max-width: 640px) {
  /* The name above its bar. */
  .axis {
    margin-left: 0;
  }
  .trow {
    grid-template-columns: minmax(0, 1fr);
    gap: 0;
    align-content: center;
  }
  .tname {
    min-height: 0;
    font-size: var(--t-xs);
    color: var(--ink-muted);
  }
  .track {
    height: 18px;
  }
}
</style>
