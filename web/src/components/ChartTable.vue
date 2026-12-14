<script setup lang="ts">
// A chart's readings as a table: a "Show as table" disclosure under a chart, or (`hidden`) a table only screen readers
// find, for a chart in a dashboard card where a disclosure wouldn't fit. Each row is one period's average.
import { computed } from 'vue'
import { t } from '@/i18n'
import { reading, tableRows, type Series } from '@/utils/chartText'

const props = withDefaults(defineProps<{ series: Series[]; from: number; to: number; rows?: number; caption: string; hidden?: boolean }>(), {
  rows: 24,
  hidden: false,
})

const table = computed(() => tableRows(props.series, props.from, props.to, props.rows))
const cell = (v: number | null, unit: string) => (v === null ? '—' : reading(v, unit))
</script>

<template>
  <div v-if="table.length" class="chart-table" :class="{ 'visually-hidden': hidden }">
    <table v-if="hidden">
      <caption>{{ caption }}</caption>
      <thead><tr><th scope="col">{{ t('ch.time') }}</th><th v-for="s in series" :key="s.name" scope="col">{{ s.name }}</th></tr></thead>
      <tbody><tr v-for="r in table" :key="r.at"><th scope="row">{{ r.label }}</th><td v-for="(v, i) in r.values" :key="i">{{ cell(v, series[i]!.unit) }}</td></tr></tbody>
    </table>
    <details v-else>
      <summary>{{ t('ch.show_table') }}</summary>
      <table>
        <caption>{{ caption }}</caption>
        <thead><tr><th scope="col">{{ t('ch.time') }}</th><th v-for="s in series" :key="s.name" scope="col">{{ s.name }}</th></tr></thead>
        <tbody><tr v-for="r in table" :key="r.at"><th scope="row">{{ r.label }}</th><td v-for="(v, i) in r.values" :key="i">{{ cell(v, series[i]!.unit) }}</td></tr></tbody>
      </table>
    </details>
  </div>
</template>

<style scoped>
details {
  margin-top: 10px;
}
summary {
  cursor: pointer;
  font-size: var(--t-s);
  color: var(--ink-muted);
  width: fit-content;
}
summary:hover {
  color: var(--ink);
}
table {
  width: 100%;
  margin-top: 8px;
  border-collapse: collapse;
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
caption {
  text-align: start;
  color: var(--ink-muted);
  font-size: var(--t-xs);
  padding-bottom: 6px;
}
th,
td {
  padding: 4px 8px;
  text-align: end;
  border-bottom: 1px solid var(--line);
}
th:first-child {
  text-align: start;
  font-weight: 500;
}
thead th {
  color: var(--ink-muted);
  font-weight: var(--weight-label);
}
</style>
