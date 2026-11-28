<script setup lang="ts">
// Scripts: named lists of actions to run by hand, from a dashboard or from automations. Each is
// `script.<id>`, on while it runs.
import { computed, onMounted, ref, watch } from 'vue'
import { RouterLink, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import RunForm from '@/components/scripts/RunForm.vue'
import { ago } from '@/automations/model'
import { fieldList } from '@/scripts/model'
import type { ScriptSummary } from '@/scripts/types'
import { useScripts } from '@/stores/scripts'
import { useHass } from '@/stores/hass'

const store = useScripts()
const hass = useHass()
const router = useRouter()
const q = ref('')
const asking = ref<string | null>(null)

onMounted(() => store.refresh())
watch(() => hass.conn, () => store.refresh())

const shown = computed(() => {
  const s = q.value.trim().toLowerCase()
  const all = [...store.list].sort((a, b) => (a.config.alias || a.id).localeCompare(b.config.alias || b.id))
  return s ? all.filter((x) => `${x.config.alias ?? ''} ${x.config.description ?? ''} ${x.id}`.toLowerCase().includes(s)) : all
})

/** Run now, or ask for its fields first. */
function start(s: ScriptSummary) {
  if (fieldList(s.config).length) asking.value = asking.value === s.id ? null : s.id
  else void store.run(s.id)
}

async function runWith(s: ScriptSummary, data: Record<string, unknown>) {
  if (await store.run(s.id, data)) asking.value = null
}
</script>

<template>
  <div class="page">
    <header class="head">
      <div>
        <h1>Scripts<NewPip id="scripts" /></h1>
        <p class="sub">Named lists of steps to run by hand, from a dashboard, or from an automation. Like automations, each runs with only the permissions it needs.</p>
      </div>
      <RouterLink v-if="store.supported !== false" to="/scripts/new" class="btn btn-primary"><Icon name="plus" :size="18" />New script</RouterLink>
    </header>

    <div v-if="store.supported === false" class="unsupported">
      <Icon name="list" :size="28" />
      <div>
        <h2>This server doesn't run Runewatt scripts</h2>
        <p>You're connected to a server that speaks the Home Assistant API but not Runewatt's scripts API. Manage scripts from that server's own interface.</p>
      </div>
    </div>

    <template v-else>
      <label v-if="store.list.length > 6" class="searchbox">
        <Icon name="search" :size="18" />
        <span class="visually-hidden">Search scripts</span>
        <input v-model="q" type="search" class="sinput" placeholder="Search scripts" />
      </label>

      <ul class="list">
        <li v-for="s in shown" :key="s.id" class="item" :data-script="s.id">
          <div class="row">
            <button
              v-if="store.running(s)"
              type="button"
              class="btn btn-small"
              :aria-label="`Stop ${s.config.alias || s.id}`"
              @click="store.stop(s.id)"
            >
              <Icon name="stop" :size="14" filled />Stop
            </button>
            <button
              v-else
              type="button"
              class="btn btn-small"
              :aria-expanded="fieldList(s.config).length ? asking === s.id : undefined"
              :aria-label="`Run ${s.config.alias || s.id}`"
              @click="start(s)"
            >
              <Icon name="play" :size="14" filled />Run
            </button>
            <button type="button" class="main" @click="router.push(`/scripts/${s.id}`)">
              <span class="alias">{{ s.config.alias || s.id }}</span>
              <span v-if="s.config.description" class="desc">{{ s.config.description }}</span>
            </button>
            <span v-if="store.running(s)" class="pill pill-accent">Running</span>
            <span v-else class="pill">{{ s.entity_id }}</span>
            <span class="when" :title="s.last_triggered ? new Date(s.last_triggered).toLocaleString() : ''">{{ s.last_triggered ? `Ran ${ago(s.last_triggered)}` : 'Not run yet' }}</span>
          </div>
          <RunForm v-if="asking === s.id" :doc="s.config" class="ask" @run="runWith(s, $event)" @cancel="asking = null" />
        </li>
        <li v-if="!store.list.length && !store.loading" class="none">
          No scripts yet. <RouterLink to="/scripts/new" class="link">Make your first one</RouterLink>: “goodnight”, “movie time”, or anything you do in the same few steps.
        </li>
      </ul>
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
  border-radius: 99px;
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
  font-weight: 700;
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
  .when {
    display: none;
  }
}
</style>
