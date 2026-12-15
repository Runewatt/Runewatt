<script setup lang="ts">
// A time window for the History and Logbook pages: preset buttons (last hour, today, yesterday,
// 7 and 30 days), Earlier and Later to step through time, and Custom with a start and an end.
import { computed } from 'vue'
import { t, type Key } from '@/i18n'
import Icon from '@/components/Icon.vue'
import { vRoving } from '@/composables/roving'
import { fromLocalInput, localInput, MAX_SPAN, rangeOf, step, type HistoryState, type Preset } from '@/history/model'

type Window = Pick<HistoryState, 'preset' | 'start' | 'end'>
const props = withDefaults(defineProps<{ presets?: Exclude<Preset, 'custom'>[]; now: number; maxSpan?: number }>(), {
  presets: () => ['1h', 'today', 'yesterday', '7d', '30d'],
  maxSpan: MAX_SPAN,
})
const model = defineModel<Window>({ required: true })

const LABEL: Record<Preset, Key> = {
  '1h': 'rng.1h',
  today: 'rng.today',
  yesterday: 'rng.yesterday',
  '24h': 'rng.24h',
  '7d': 'rng.7d',
  '30d': 'rng.30d',
  custom: 'rng.custom',
}
const range = computed(() => rangeOf(model.value, props.now))
const atNow = computed(() => range.value.end >= props.now - 60_000)

function pick(p: Preset) {
  if (p === 'custom') model.value = { preset: 'custom', start: range.value.start, end: range.value.end }
  else model.value = { preset: p }
}
function move(dir: -1 | 1) {
  const r = step(range.value, dir, props.now)
  model.value = { preset: 'custom', start: r.start, end: r.end }
}
function setStart(v: string) {
  const s = fromLocalInput(v)
  if (s === undefined) return
  const end = Math.min(range.value.end, s + props.maxSpan)
  model.value = { preset: 'custom', start: s, end: Math.max(end, s + 60_000) }
}
function setEnd(v: string) {
  const e = fromLocalInput(v)
  if (e === undefined) return
  const start = Math.max(range.value.start, e - props.maxSpan)
  model.value = { preset: 'custom', start: Math.min(start, e - 60_000), end: e }
}
</script>

<template>
  <div class="range-picker">
    <div class="kinds" role="radiogroup" v-roving :aria-label="t('rng.label')">
      <button
        v-for="p in [...presets, 'custom' as const]"
        :key="p"
        type="button"
        role="radio"
        class="kind"
        :aria-checked="model.preset === p"
        :data-testid="`range-${p}`"
        @click="pick(p)"
      >
        {{ t(LABEL[p]) }}
      </button>
    </div>
    <div class="nav">
      <button type="button" class="icon-btn" :aria-label="t('eg.earlier')" data-testid="range-earlier" @click="move(-1)"><Icon name="prev" :size="18" /></button>
      <button type="button" class="icon-btn" :aria-label="t('eg.later')" :disabled="atNow" data-testid="range-later" @click="move(1)"><Icon name="next" :size="18" /></button>
    </div>
    <div v-if="model.preset === 'custom'" class="custom">
      <label>
        <span>{{ t('rng.from') }}</span>
        <input class="input" type="datetime-local" :value="localInput(range.start)" :max="localInput(now)" data-testid="range-start" @change="setStart(($event.target as HTMLInputElement).value)" />
      </label>
      <label>
        <span>{{ t('rng.to') }}</span>
        <input class="input" type="datetime-local" :value="localInput(range.end)" data-testid="range-end" @change="setEnd(($event.target as HTMLInputElement).value)" />
      </label>
    </div>
  </div>
</template>

<style scoped>
.range-picker {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px 12px;
}
.kinds {
  display: inline-flex;
  flex-wrap: wrap;
  padding: 3px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: 1px solid var(--line);
  max-width: 100%;
}
.kind {
  min-height: 36px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  background: none;
  border: 0;
  color: var(--ink-muted);
  white-space: nowrap;
}
.kind[aria-checked='true'] {
  background: var(--selection-soft);
  color: var(--ink);
  font-weight: var(--weight-label);
}
.nav {
  display: inline-flex;
  gap: 6px;
}
.icon-btn {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: var(--radius-dot);
  border: 1px solid var(--line);
  background: var(--surface);
  color: var(--ink);
}
.icon-btn:disabled {
  opacity: 0.4;
}
.custom {
  display: flex;
  flex-wrap: wrap;
  gap: 8px 12px;
}
.custom label {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.custom .input {
  min-height: 36px;
}
@media (max-width: 520px) {
  .kind {
    padding: 0 10px;
  }
  /* Two rows of choices read as a panel, not a stretched pill. */
  .kinds {
    width: 100%;
    border-radius: var(--radius-m);
  }
  .custom,
  .custom label {
    width: 100%;
  }
  .custom .input {
    flex: 1;
    min-width: 0;
  }
}
</style>
