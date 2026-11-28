<script setup lang="ts">
// Scenes: how a set of entities should be, set all at once. Each is `scene.<id>`.
import { computed, onMounted, ref, watch } from 'vue'
import { RouterLink, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { ago } from '@/automations/model'
import { entitiesOf } from '@/scenes/model'
import type { SceneSummary } from '@/scenes/types'
import { useScenes } from '@/stores/scenes'
import { useHass } from '@/stores/hass'

const store = useScenes()
const hass = useHass()
const router = useRouter()
const q = ref('')

onMounted(() => store.refresh())
watch(() => hass.conn, () => store.refresh())

const name = (eid: string) => (hass.entities[eid]?.attributes.friendly_name as string | undefined) ?? eid
const shown = computed(() => {
  const s = q.value.trim().toLowerCase()
  const all = [...store.list].sort((a, b) => (a.config.name || a.id).localeCompare(b.config.name || b.id))
  return s ? all.filter((x) => `${x.config.name ?? ''} ${x.id} ${entitiesOf(x.config).map(([e]) => `${e} ${name(e)}`).join(' ')}`.toLowerCase().includes(s)) : all
})

function summary(s: SceneSummary): string {
  const ids = entitiesOf(s.config).map(([e]) => name(e))
  const head = ids.slice(0, 3).join(', ')
  return ids.length > 3 ? `${head} and ${ids.length - 3} more` : head
}
</script>

<template>
  <div class="page">
    <header class="head">
      <div>
        <h1>Scenes<NewPip id="scenes" /></h1>
        <p class="sub">How a set of lights and devices should be, set all at once: “movie night”, “good night”. Set a room up, capture it, and it’s a scene.</p>
      </div>
      <RouterLink v-if="store.supported !== false" to="/scenes/new" class="btn btn-primary"><Icon name="plus" :size="18" />New scene</RouterLink>
    </header>

    <div v-if="store.supported === false" class="unsupported">
      <Icon name="list" :size="28" />
      <div>
        <h2>This server doesn't keep Runewatt scenes</h2>
        <p>You're connected to a server that speaks the Home Assistant API but not Runewatt's scenes API. Manage scenes from that server's own interface.</p>
      </div>
    </div>

    <template v-else>
      <label v-if="store.list.length > 6" class="searchbox">
        <Icon name="search" :size="18" />
        <span class="visually-hidden">Search scenes</span>
        <input v-model="q" type="search" class="sinput" placeholder="Search scenes" />
      </label>

      <ul class="list">
        <li v-for="s in shown" :key="s.id" class="item" :data-scene="s.id">
          <button type="button" class="btn btn-small" :aria-label="`Activate ${s.config.name || s.id}`" @click="store.activate({ entity_id: s.entity_id, name: s.config.name })">
            <Icon name="sparkle" :size="14" />Activate
          </button>
          <button type="button" class="main" @click="router.push(`/scenes/${s.id}`)">
            <span class="alias">{{ s.config.name || s.id }}</span>
            <span class="desc">{{ summary(s) }}</span>
          </button>
          <span class="pill">{{ entitiesOf(s.config).length }} {{ entitiesOf(s.config).length === 1 ? 'entity' : 'entities' }}</span>
          <span class="when" :title="store.lastActivated(s) ? new Date(store.lastActivated(s)!).toLocaleString() : ''">{{ store.lastActivated(s) ? `Activated ${ago(store.lastActivated(s))}` : 'Not activated yet' }}</span>
        </li>
        <li v-if="!store.list.length && !store.loading" class="none">
          No scenes yet. <RouterLink to="/scenes/new" class="link">Make your first one</RouterLink>: set a room the way you like it, then capture it.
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
  display: grid;
  grid-template-columns: 104px minmax(0, 1fr) auto 150px;
  align-items: center;
  gap: 14px;
  padding: 10px 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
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
.none {
  padding: 22px;
  border-radius: var(--radius-m);
  border: 1.5px dashed var(--line);
  color: var(--ink-muted);
}
@media (max-width: 720px) {
  .item {
    grid-template-columns: auto minmax(0, 1fr) auto;
  }
  .when {
    display: none;
  }
}
</style>
