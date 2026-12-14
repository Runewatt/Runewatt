<script setup lang="ts">
// "Why didn't it happen?": pick something in the house and a time, and see every automation
// that uses it, what each run did, and, for ones that never ran, whether what they watch even
// changed (`runewatt/automations/search_runs`).
import { computed, ref } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import TraceView from '@/components/automations/TraceView.vue'
import { ago, describeTrigger, OUTCOME_PILL, outcomeWord } from '@/automations/model'
import type { Block, RunSearch, Trace } from '@/automations/types'
import { useAutomations } from '@/stores/automations'
import { useHass } from '@/stores/hass'
import { locale, t, type Key } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const store = useAutomations()
const hass = useHass()

const SPANS = { '1h': ['atc.span_1h', 3_600_000], '1d': ['atc.span_1d', 86_400_000], '7d': ['atc.span_7d', 7 * 86_400_000] } as const satisfies Record<string, readonly [Key, number]>
const NONE: Record<keyof typeof SPANS, Key> = { '1h': 'atc.none_1h', '1d': 'atc.none_1d', '7d': 'atc.none_7d' }
const either = (xs: string[]) => new Intl.ListFormat(locale.value, { type: 'disjunction' }).format(xs)
type Span = keyof typeof SPANS

const entity = ref('')
const span = ref<Span>('1d')
const result = ref<RunSearch | null>(null)
const error = ref('')
const busy = useBusy()
const open = ref<Trace | null>(null)

const entityIds = computed(() => Object.keys(hass.entities).sort())
const name = (id: string) => (hass.entities[id]?.attributes?.friendly_name as string | undefined) || id
const known = computed(() => entityIds.value.includes(entity.value.trim()))

function look() {
  const id = entity.value.trim()
  if (!id) return
  return busy.run('look', async () => {
    error.value = ''
    open.value = null
    try {
      const end = new Date()
      const start = new Date(end.getTime() - SPANS[span.value][1])
      result.value = await store.searchRuns({ entity_id: id, start: start.toISOString(), end: end.toISOString() })
    } catch (e) {
      result.value = null
      error.value = e instanceof Error ? e.message : String(e)
    }
  })
}

function toggle(automationId: string, runId: string) {
  if (open.value?.run_id === runId) {
    open.value = null
    return
  }
  return busy.run(`trace:${runId}`, async () => {
    try {
      open.value = await store.trace(automationId, runId)
    } catch (e) {
      error.value = e instanceof Error ? e.message : String(e)
    }
  })
}

type Involved = NonNullable<RunSearch['automations']>[number]

const runsOf = (id: string) => result.value?.runs.filter((r) => r.automation_id === id) ?? []

/** Why an automation that uses it didn't run, as far as the answer can tell. */
function quiet(a: Involved): string {
  if (!a.enabled) return t('atc.was_off')
  const changes = Object.entries(a.trigger_changes ?? {})
  const starts = either(a.triggers.map((b) => describeTrigger(b as Block, name)))
  if (changes.length && changes.every(([, n]) => n === 0)) {
    return t('atc.no_change', { what: either(changes.map(([e]) => name(e))), count: changes.length })
  }
  if (changes.length) {
    const what = changes.filter(([, n]) => n > 0).map(([e, n]) => t('atc.changed_n', { name: name(e), count: n })).join(', ')
    return t('atc.unmatched', { what, starts })
  }
  return starts ? t('atc.starts_on', { starts }) : t('atc.hand_only')
}
</script>

<template>
  <section class="why" aria-labelledby="why-h">
    <h2 id="why-h"><Icon name="search" :size="20" />{{ t('atc.why') }}</h2>
    <p class="sub">{{ t('atc.why_sub') }}</p>
    <form class="ask" @submit.prevent="look">
      <label class="ask-field">
        <span class="visually-hidden">{{ t('aue.entity') }}</span>
        <input v-model="entity" class="input" list="why-entities" placeholder="light.porch" autocomplete="off" spellcheck="false" />
        <datalist id="why-entities">
          <option v-for="id in entityIds" :key="id" :value="id">{{ name(id) }}</option>
        </datalist>
      </label>
      <label class="ask-field">
        <span class="visually-hidden">{{ t('atc.span') }}</span>
        <select v-model="span" class="input">
          <option v-for="(s, k) in SPANS" :key="k" :value="k">{{ t(s[0]) }}</option>
        </select>
      </label>
      <button v-busy="busy.is('look')" type="submit" class="btn btn-primary" :disabled="!entity.trim()">{{ t('atc.look') }}</button>
    </form>
    <p v-if="entity.trim() && !known && !result" class="help">{{ t('atc.unknown') }}</p>
    <p v-if="error" class="err" role="alert">{{ error }}</p>

    <div v-if="result?.automations" class="answer" aria-live="polite">
      <p v-if="!result.automations.length" class="help">
        {{ t(NONE[span], { name: name(result.entity_id!) }) }}
      </p>
      <article v-for="a in result.automations" :key="a.id" class="auto">
        <header>
          <RouterLink :to="`/automations/${a.id}`" class="alias">{{ a.alias || a.id }}</RouterLink>
          <span class="count">{{ a.runs ? t('atc.runs', { count: a.runs }) : t('atc.no_runs') }}</span>
        </header>
        <p v-if="!a.uses" class="help">{{ t('atc.indirect') }}</p>
        <p v-if="!a.runs" class="quiet">{{ quiet(a) }}</p>
        <ol v-else class="runs">
          <li v-for="r in runsOf(a.id)" :key="r.run_id">
            <button type="button" class="run" :aria-expanded="open?.run_id === r.run_id" :aria-busy="busy.is(`trace:${r.run_id}`) || undefined" @click="toggle(a.id, r.run_id)">
              <span class="pill" :class="OUTCOME_PILL[r.outcome]">{{ outcomeWord(r.outcome) }}</span>
              <time class="when" :datetime="r.started" :title="new Date(r.started).toLocaleString(locale)">{{ ago(r.started) }}</time>
              <span class="rdesc">{{ r.message || r.trigger.description }}</span>
              <span class="busy-spinner" :class="{ on: busy.is(`trace:${r.run_id}`) }" aria-hidden="true"></span>
            </button>
            <TraceView v-if="open?.run_id === r.run_id" :trace="open" compact class="nested" />
          </li>
        </ol>
      </article>
      <p v-if="result.truncated" class="help">{{ t('atc.newest', { count: result.runs.length }) }}</p>
    </div>
  </section>
</template>

<style scoped>
.why {
  margin-top: 36px;
}
.why h2 {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-xl);
}
.sub,
.help {
  color: var(--ink-muted);
  margin-top: 6px;
  max-width: 62ch;
}
.ask {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  margin-top: 14px;
}
.ask-field {
  display: flex;
}
.ask-field:first-child {
  flex: 1 1 260px;
}
.ask-field:first-child .input {
  width: 100%;
}
.err {
  color: var(--danger);
  margin-top: 10px;
}
.answer {
  display: grid;
  gap: 12px;
  margin-top: 18px;
}
.auto {
  border: 1px solid var(--line);
  border-radius: var(--radius-m);
  padding: 14px 16px;
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
}
.auto header {
  display: flex;
  justify-content: space-between;
  align-items: baseline;
  gap: 12px;
}
.alias {
  font-weight: var(--weight-label);
  color: var(--ink);
}
.count {
  color: var(--ink-muted);
  font-size: var(--t-s);
  white-space: nowrap;
}
.quiet {
  margin-top: 8px;
}
.runs {
  list-style: none;
  margin-top: 8px;
  display: grid;
  gap: 4px;
}
.run {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  text-align: left;
  padding: 6px 4px;
  border-radius: var(--radius-s);
}
.run:hover {
  background: var(--surface-2);
}
.when {
  color: var(--ink-muted);
  font-size: var(--t-s);
  white-space: nowrap;
}
.rdesc {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.nested {
  margin: 6px 0 10px;
}
</style>
