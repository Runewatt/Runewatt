<script setup lang="ts">
// A rate plan (docs/energy.md, "Rate plans and forecasts"): a list of periods, each with a
// name, days of the week, a start and end time, a price per kWh, and optionally months (a
// season) and a monthly threshold (a tier). Where periods overlap the narrower one applies.
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import { locale, t } from '@/i18n'
import { DAY_KEYS, newPeriod, periodProblem, type DayKey, type RatePeriod } from '@/energy/model'

const props = defineProps<{ modelValue: RatePeriod[]; testid: string; label: string }>()
const emit = defineEmits<{ 'update:modelValue': [RatePeriod[]] }>()

const MAX_PERIODS = 48
// 1 January 2024 was a Monday.
const dayNames = computed(() => DAY_KEYS.map((_, i) => new Date(2024, 0, 1 + i).toLocaleDateString(locale.value, { weekday: 'short' })))
const dayLong = computed(() => DAY_KEYS.map((_, i) => new Date(2024, 0, 1 + i).toLocaleDateString(locale.value, { weekday: 'long' })))
const monthNames = computed(() => Array.from({ length: 12 }, (_, i) => new Date(2024, i, 1).toLocaleDateString(locale.value, { month: 'short' })))
const monthLong = computed(() => Array.from({ length: 12 }, (_, i) => new Date(2024, i, 1).toLocaleDateString(locale.value, { month: 'long' })))

function put(next: RatePeriod[]) {
  emit('update:modelValue', next)
}
function change(i: number, patch: Partial<RatePeriod>) {
  put(props.modelValue.map((p, j) => (j === i ? { ...p, ...patch } : p)))
}
function toggleDay(i: number, d: DayKey) {
  const p = props.modelValue[i]!
  const days = p.days.includes(d) ? p.days.filter((x) => x !== d) : DAY_KEYS.filter((x) => x === d || p.days.includes(x))
  change(i, { days })
}
function toggleMonth(i: number, m: number) {
  const p = props.modelValue[i]!
  // The last month stays: no months is all year, which the box above is for.
  if (p.months.length === 1 && p.months[0] === m) return
  change(i, { months: p.months.includes(m) ? p.months.filter((x) => x !== m) : [...p.months, m].sort((a, b) => a - b) })
}
/** Whether a period is limited to some months (a season). */
const seasonal = (p: RatePeriod) => p.months.length > 0
function setSeasonal(i: number, on: boolean) {
  // Months start as the current one; unticking clears them (all year).
  change(i, on ? { months: [new Date().getMonth() + 1] } : { months: [] })
}
function setTier(i: number, on: boolean) {
  change(i, { from_kwh: on ? 0 : null })
}
const num = (v: string) => (v.trim() === '' || !Number.isFinite(Number(v)) ? null : Number(v))
/** An end before the start runs past midnight (the same time is the whole day). */
const overnight = (p: RatePeriod) => p.end !== '24:00' && p.end < p.start
const problems = computed(() => props.modelValue.map(periodProblem))
</script>

<template>
  <div class="plan" :data-testid="testid">
    <p v-if="!modelValue.length" class="help" :data-testid="`${testid}-empty`">{{ t('eg.rp_empty') }}</p>
    <fieldset v-for="(p, i) in modelValue" :key="i" class="period" :data-testid="`${testid}-${i}`">
      <legend class="visually-hidden">{{ t('eg.rp_period_n', { plan: label, n: i + 1 }) }}</legend>
      <div class="top">
        <label class="field name">
          <span>{{ t('eg.rp_name') }}</span>
          <input class="input" :value="p.name" maxlength="64" :placeholder="t('eg.rp_name_ph')" required data-testid="rp-name" @input="change(i, { name: ($event.target as HTMLInputElement).value })" />
        </label>
        <label class="field">
          <span>{{ t('eg.rp_from') }}</span>
          <input class="input" type="time" :value="p.start" data-testid="rp-start" @change="change(i, { start: ($event.target as HTMLInputElement).value })" />
        </label>
        <label class="field">
          <span>{{ t('eg.rp_to') }}</span>
          <input class="input" type="time" :value="p.end === '24:00' ? '00:00' : p.end" data-testid="rp-end" @change="change(i, { end: ($event.target as HTMLInputElement).value })" />
        </label>
        <label class="field">
          <span>{{ t('eg.rp_price') }}</span>
          <input class="input" type="number" step="0.0001" inputmode="decimal" :value="p.price ?? ''" required data-testid="rp-price" @input="change(i, { price: num(($event.target as HTMLInputElement).value) })" />
        </label>
        <button type="button" class="icon-btn" :aria-label="t('eg.rp_remove', { n: i + 1 })" data-testid="rp-remove" @click="put(modelValue.filter((_, j) => j !== i))"><Icon name="trash" :size="16" /></button>
      </div>
      <div class="toggles" role="group" :aria-label="t('eg.rp_days')">
        <button v-for="(d, k) in DAY_KEYS" :key="d" type="button" class="tog" :aria-pressed="p.days.includes(d)" :aria-label="dayLong[k]" :data-testid="`rp-day-${d}`" @click="toggleDay(i, d)">{{ dayNames[k] }}</button>
        <span v-if="overnight(p)" class="note" data-testid="rp-overnight">{{ t('eg.rp_overnight') }}</span>
      </div>
      <div class="extras">
        <label class="check">
          <input type="checkbox" :checked="seasonal(p)" data-testid="rp-seasons" @change="setSeasonal(i, ($event.target as HTMLInputElement).checked)" />
          {{ t('eg.rp_seasons') }}
        </label>
        <label class="check">
          <input type="checkbox" :checked="p.from_kwh != null" data-testid="rp-tier" @change="setTier(i, ($event.target as HTMLInputElement).checked)" />
          {{ t('eg.rp_tier') }}
        </label>
      </div>
      <div v-if="seasonal(p)" class="toggles" role="group" :aria-label="t('eg.rp_months')">
        <button v-for="m in 12" :key="m" type="button" class="tog" :aria-pressed="p.months.includes(m)" :aria-label="monthLong[m - 1]" :data-testid="`rp-month-${m}`" @click="toggleMonth(i, m)">{{ monthNames[m - 1] }}</button>
      </div>
      <label v-if="p.from_kwh != null" class="field tier">
        <span>{{ t('eg.rp_from_kwh') }}</span>
        <input class="input" type="number" min="0" step="1" inputmode="decimal" :value="p.from_kwh" data-testid="rp-from-kwh" @input="change(i, { from_kwh: num(($event.target as HTMLInputElement).value) ?? 0 })" />
      </label>
      <p v-if="problems[i]" class="problem" data-testid="rp-problem">{{ t(problems[i]!) }}</p>
    </fieldset>
    <div class="foot">
      <button type="button" class="btn btn-small" :disabled="modelValue.length >= MAX_PERIODS" :data-testid="`${testid}-add`" @click="put([...modelValue, newPeriod()])"><Icon name="plus" :size="16" />{{ t('eg.rp_add') }}</button>
      <span v-if="modelValue.length > 1" class="help">{{ t('eg.rp_overlap') }}</span>
    </div>
  </div>
</template>

<style scoped>
.plan {
  display: grid;
  gap: 12px;
  min-width: 0;
}
.period {
  display: grid;
  gap: 10px;
  margin: 0;
  padding: 12px 14px;
  border: 1px solid var(--line);
  border-radius: var(--radius-m);
  min-width: 0;
}
.top {
  display: grid;
  grid-template-columns: minmax(10rem, 2fr) repeat(3, minmax(7rem, 1fr)) auto;
  align-items: end;
  gap: 10px 12px;
}
@media (max-width: 640px) {
  .top {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .top .name {
    grid-column: 1 / -1;
  }
}
.field {
  display: grid;
  gap: 6px;
  min-width: 0;
}
.tier {
  max-width: 16rem;
}
.input {
  min-width: 0;
  max-width: 100%;
}
.toggles {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
}
.tog {
  min-height: 32px;
  min-width: 3.2em;
  padding: 0 10px;
  border-radius: var(--radius-pill);
  border: 1px solid var(--line);
  background: var(--surface);
  color: var(--ink-muted);
}
.tog[aria-pressed='true'] {
  background: var(--selection-soft);
  color: var(--ink);
  font-weight: var(--weight-label);
}
.extras {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 18px;
}
.check {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-height: 32px;
}
.note,
.help {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.problem {
  color: var(--danger, var(--ink));
  font-size: var(--t-s);
}
.foot {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px 14px;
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
</style>
