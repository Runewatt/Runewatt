<script setup lang="ts">
// Scripts: named lists of actions to run by hand, from a dashboard or from automations. Each is
// `script.<id>`, on while it runs.
import { computed, onMounted, ref, watch } from 'vue'
import { RouterLink, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import RecentlyDeleted from '@/components/RecentlyDeleted.vue'
import RunForm from '@/components/scripts/RunForm.vue'
import { ago } from '@/automations/model'
import { fieldList } from '@/scripts/model'
import type { ScriptSummary } from '@/scripts/types'
import { useScripts } from '@/stores/scripts'
import { useHass } from '@/stores/hass'
import { aroundLink, locale, t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const store = useScripts()
const hass = useHass()
const router = useRouter()
const q = ref('')
const asking = ref<string | null>(null)
const busy = useBusy()

onMounted(() => Promise.all([store.refresh(), store.loadTrash()]))
watch(() => hass.conn, () => Promise.all([store.refresh(), store.loadTrash()]))

const shown = computed(() => {
  const s = q.value.trim().toLowerCase()
  const all = [...store.list].sort((a, b) => (a.config.alias || a.id).localeCompare(b.config.alias || b.id))
  return s ? all.filter((x) => `${x.config.alias ?? ''} ${x.config.description ?? ''} ${x.id}`.toLowerCase().includes(s)) : all
})

/** Run now, or ask for its fields first. */
function start(s: ScriptSummary) {
  if (fieldList(s.config).length) asking.value = asking.value === s.id ? null : s.id
  else return busy.run(`run:${s.id}`, () => store.run(s.id))
}

const none = computed(() => aroundLink(t('sp.none')))

function runWith(s: ScriptSummary, data: Record<string, unknown>) {
  return busy.run(`run:${s.id}`, async () => {
    if (await store.run(s.id, data)) asking.value = null
  })
}
</script>

<template>
  <div class="page">
    <header class="head">
      <div>
        <h1>{{ t('nav.scripts') }}<NewPip id="scripts" /></h1>
        <p class="sub">{{ t('sp.sub') }}</p>
      </div>
      <RouterLink v-if="store.supported !== false" to="/scripts/new" class="btn btn-primary"><Icon name="plus" :size="18" />{{ t('sp.new') }}</RouterLink>
    </header>

    <div v-if="store.supported === false" class="unsupported">
      <Icon name="list" :size="28" />
      <div>
        <h2>{{ t('sp.unsupported_title') }}</h2>
        <p>{{ t('sp.unsupported') }}</p>
      </div>
    </div>

    <template v-else>
      <label v-if="store.list.length > 6" class="searchbox">
        <Icon name="search" :size="18" />
        <span class="visually-hidden">{{ t('sp.search') }}</span>
        <input v-model="q" type="search" class="sinput" :placeholder="t('sp.search')" />
      </label>

      <ul class="list">
        <li v-for="s in shown" :key="s.id" class="item" :data-script="s.id">
          <div class="row">
            <button
              v-if="store.running(s)"
              v-busy="busy.is(`stop:${s.id}`)"
              type="button"
              class="btn btn-small"
              :aria-label="t('sp.stop_named', { name: s.config.alias || s.id })"
              @click="busy.run(`stop:${s.id}`, () => store.stop(s.id))"
            >
              <Icon name="stop" :size="14" filled />{{ t('sp.stop') }}
            </button>
            <button
              v-else
              v-busy="busy.is(`run:${s.id}`) && asking !== s.id"
              type="button"
              class="btn btn-small"
              :aria-expanded="fieldList(s.config).length ? asking === s.id : undefined"
              :aria-label="t('sp.run_named', { name: s.config.alias || s.id })"
              @click="start(s)"
            >
              <Icon name="play" :size="14" filled />{{ t('sp.run') }}
            </button>
            <button type="button" class="main" @click="router.push(`/scripts/${s.id}`)">
              <span class="alias">{{ s.config.alias || s.id }}</span>
              <span v-if="s.config.description" class="desc">{{ s.config.description }}</span>
            </button>
            <span v-if="store.running(s)" class="pill pill-accent">{{ t('ls.running') }}</span>
            <span v-else class="pill id">{{ s.entity_id }}</span>
            <span class="when" :title="s.last_triggered ? new Date(s.last_triggered).toLocaleString(locale) : ''">{{ s.last_triggered ? t('ls.ran', { when: ago(s.last_triggered) }) : t('ls.not_run') }}</span>
          </div>
          <RunForm v-if="asking === s.id" :doc="s.config" class="ask" :busy="busy.is(`run:${s.id}`)" @run="runWith(s, $event)" @cancel="asking = null" />
        </li>
        <li v-if="!store.list.length && !store.loading" class="none">
          {{ none[0] }}<RouterLink to="/scripts/new" class="link">{{ t('sp.make_first') }}</RouterLink>{{ none[1] }}
        </li>
      </ul>
      <RecentlyDeleted :items="store.trashed" @restore="store.restore" @purge="store.purge" />
    </template>
  </div>
</template>

<style scoped>
.page {
  max-width: 1100px;
}
.head {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 20px;
  flex-wrap: wrap;
  margin-bottom: 22px;
}
.head h1 {
  font-size: var(--t-3xl);
  font-stretch: 85%;
}
.sub {
  color: var(--ink-muted);
  margin-top: 6px;
  max-width: 62ch;
}
.unsupported {
  display: flex;
  gap: 16px;
  padding: 22px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
}
.unsupported p {
  color: var(--ink-muted);
  margin-top: 4px;
}
.searchbox {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 0 14px;
  margin-bottom: 12px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
  color: var(--ink-muted);
}
.sinput {
  flex: 1;
  min-height: 44px;
  background: none;
  border: 0;
  outline: none;
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
}
.item {
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
}
.row {
  display: grid;
  grid-template-columns: 84px minmax(0, 1fr) auto 130px;
  align-items: center;
  gap: 14px;
  padding: 10px 16px;
}
.main {
  display: grid;
  text-align: left;
  padding: 6px 0;
  min-width: 0;
}
.alias {
  font-weight: var(--weight-strong);
}
.desc {
  font-size: var(--t-s);
  color: var(--ink-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.when {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  text-align: right;
}
.ask {
  padding: 4px 16px 16px;
  max-width: 520px;
}
.none {
  padding: 22px;
  border-radius: var(--radius-m);
  border: 1.5px dashed var(--line);
  color: var(--ink-muted);
}
@media (max-width: 720px) {
  .row {
    grid-template-columns: auto minmax(0, 1fr) auto;
  }
  .when,
  .pill.id {
    display: none;
  }
}
@media (max-width: 520px) {
  /* Two lines of description on a phone, not a third of one. */
  .desc {
    white-space: normal;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }
}
</style>
