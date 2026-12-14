<script setup lang="ts">
import { computed } from 'vue'
import { describeScope, scopeRisk, type ScopeInfo } from '@/tokens/model'
import { t, type Key } from '@/i18n'

const props = defineProps<{ scope: string; catalog?: ScopeInfo[]; raw?: boolean }>()
const risk = computed(() => scopeRisk(props.scope, props.catalog))
const label = computed(() => (props.raw ? props.scope : describeScope(props.scope, props.catalog)))
const RISK_KEY: Record<string, Key> = { low: 'tk.r_low', review: 'tk.r_review', high: 'tk.r_high' }
const riskWord = computed(() => t(RISK_KEY[risk.value]!))
</script>

<template>
  <span class="chip" :data-risk="risk" :title="raw ? riskWord : `${scope} (${riskWord})`">
    <span class="dot" aria-hidden="true"></span>{{ label }}<span class="visually-hidden">, {{ riskWord }}</span>
  </span>
</template>

<style scoped>
.chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 3px 10px 3px 8px;
  border-radius: var(--radius-pill);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  white-space: nowrap;
  background: var(--surface-2);
  color: var(--ink);
  border: 1px solid var(--line);
}
.dot {
  width: 7px;
  height: 7px;
  border-radius: var(--radius-dot);
  background: var(--state-locked);
  flex: none;
}
.chip[data-risk='review'] {
  background: color-mix(in oklab, var(--warn) 12%, var(--surface));
  border-color: color-mix(in oklab, var(--warn) 35%, transparent);
}
.chip[data-risk='review'] .dot {
  background: var(--warn);
}
.chip[data-risk='high'] {
  background: color-mix(in oklab, var(--danger) 13%, var(--surface));
  border-color: color-mix(in oklab, var(--danger) 40%, transparent);
}
.chip[data-risk='high'] .dot {
  background: var(--danger);
}
</style>
