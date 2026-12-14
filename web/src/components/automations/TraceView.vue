<script setup lang="ts">
// A run, step by step: what started it, each condition, each action and what it did.
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Step, Trace } from '@/automations/types'
import { OUTCOME_PILL, outcomeWord, pathLabel } from '@/automations/model'
import { locale, t as tr } from '@/i18n'

const props = defineProps<{ trace: Trace; compact?: boolean }>()

const when = computed(() => new Date(props.trace.started).toLocaleString(locale.value, { dateStyle: 'medium', timeStyle: 'medium' }))

/** The most telling part of a step's detail, in a line. */
function gist(s: Step): string {
  const d = s.detail ?? {}
  if (s.kind === 'call') {
    const t = d.resolved ?? (d.target as Record<string, unknown> | undefined)?.entity_id
    const list = Array.isArray(t) ? t.join(', ') : t ? String(t) : ''
    return `${d.action ?? ''}${list ? ` → ${list}` : ''}`
  }
  if (s.kind === 'delay' && d.seconds !== undefined) return `${d.seconds} s`
  if (s.kind === 'event') return d.dry_run ? tr('atc.not_fired', { event: String(d.event_type ?? '') }) : String(d.event_type ?? '')
  if (s.kind === 'wait') return d.timed_out ? tr('atc.timed_out') : d.completed ? tr('atc.done') : d.dry_run ? String(d.dry_run) : ''
  if (s.kind === 'choose') return tr('atc.chose', { which: JSON.stringify(d.chose) })
  if (s.kind === 'if') return d.result ? tr('atc.w_then') : tr('atc.w_else')
  if (s.kind === 'repeat') return d.passes !== undefined ? tr('atc.passes', { count: Number(d.passes) }) : d.dry_run ? String(d.dry_run) : ''
  if (s.kind === 'condition' && d.condition) return String(d.condition)
  if (d.message) return String(d.message)
  if (d.reason) return String(d.reason)
  return ''
}

function details(s: Step): string {
  const d = s.detail
  return d && Object.keys(d).length ? JSON.stringify(d, null, 2) : ''
}
</script>

<template>
  <div class="trace" :class="{ compact }">
    <div class="top">
      <span class="pill" :class="OUTCOME_PILL[trace.outcome]">{{ outcomeWord(trace.outcome) }}</span>
      <span v-if="trace.dry_run" class="pill">{{ tr('aue.dry') }}</span>
      <time class="when" :datetime="trace.started">{{ when }}</time>
    </div>
    <p class="trigger"><Icon name="bolt" :size="15" />{{ trace.trigger?.description || tr('aue.by_hand') }}</p>
    <p v-if="trace.message" class="msg" :data-outcome="trace.outcome">{{ trace.message }}</p>

    <ol v-if="trace.conditions.length || trace.steps.length" class="steps">
      <li v-for="(s, i) in trace.conditions" :key="'c' + i" class="step" :data-ok="s.result">
        <span class="mark" aria-hidden="true"><Icon :name="s.result ? 'check' : 'close'" :size="14" /></span>
        <div class="what">
          <span class="label">{{ pathLabel(s.path) }}</span>
          <span class="gist">{{ s.result ? tr('atc.true') : tr('atc.false') }}{{ gist(s) ? ` · ${gist(s)}` : '' }}</span>
          <small v-if="s.error" class="err">{{ s.error }}</small>
          <details v-if="!compact && details(s)"><summary>{{ tr('atc.details') }}</summary><pre>{{ details(s) }}</pre></details>
        </div>
      </li>
      <li v-for="(s, i) in trace.steps" :key="'s' + i" class="step" :data-ok="s.error ? false : s.result ?? true" :data-kind="s.kind">
        <span class="mark" aria-hidden="true"><Icon :name="s.error ? 'alert' : s.kind === 'skipped' ? 'minus' : 'check'" :size="14" /></span>
        <div class="what">
          <span class="label">{{ pathLabel(s.path) }} <span class="kind">{{ s.kind }}</span></span>
          <span v-if="gist(s)" class="gist">{{ gist(s) }}</span>
          <small v-if="s.error" class="err">{{ s.error }}</small>
          <details v-if="!compact && details(s)"><summary>{{ tr('atc.details') }}</summary><pre>{{ details(s) }}</pre></details>
        </div>
      </li>
    </ol>
    <p v-if="trace.truncated" class="note">{{ tr('atc.truncated') }}</p>
  </div>
</template>

<style scoped>
.trace {
  display: grid;
  gap: 10px;
}
.top {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.when {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.trigger {
  display: flex;
  align-items: center;
  gap: 8px;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.msg {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.msg[data-outcome='error'],
.msg[data-outcome='refused'] {
  color: var(--danger);
}
.steps {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 2px;
  border-left: 2px solid var(--line);
  margin-left: 9px;
}
.step {
  display: grid;
  grid-template-columns: 20px minmax(0, 1fr);
  gap: 10px;
  padding: 6px 0 6px 0;
  margin-left: -11px;
}
.mark {
  width: 20px;
  height: 20px;
  border-radius: var(--radius-pill);
  display: grid;
  place-items: center;
  background: var(--on-soft);
  color: var(--on);
}
.step[data-ok='false'] .mark {
  background: var(--danger-soft);
  color: var(--danger);
}
.step[data-kind='skipped'] .mark {
  background: var(--surface-2);
  color: var(--ink-muted);
}
.what {
  display: grid;
  gap: 2px;
  min-width: 0;
}
.label {
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.kind {
  font-weight: 400;
  color: var(--ink-muted);
  font-size: var(--t-xs);
  margin-left: 4px;
}
.gist {
  font-size: var(--t-s);
  color: var(--ink-muted);
  overflow-wrap: anywhere;
}
.err {
  color: var(--danger);
  font-size: var(--t-s);
}
details summary {
  cursor: pointer;
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
pre {
  margin: 6px 0 0;
  padding: 10px;
  border-radius: var(--radius-s);
  background: var(--surface-2);
  font-size: var(--t-xs);
  overflow: auto;
  max-height: 240px;
}
.note {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
</style>
