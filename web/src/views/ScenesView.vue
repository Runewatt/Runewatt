<script setup lang="ts">
// Scenes: how a set of entities should be, set all at once. Each is `scene.<id>`.
import { computed, onMounted, ref, watch } from 'vue'
import { RouterLink, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import SceneExtras from '@/components/cards/SceneExtras.vue'
import { useUi } from '@/stores/ui'
import NewPip from '@/components/NewPip.vue'
import RecentlyDeleted from '@/components/RecentlyDeleted.vue'
import IdeaList from '@/components/IdeaList.vue'
import { MAX_IDEAS } from '@/automations/ideas'
import { sceneIdeas } from '@/scenes/ideas'
import { ago } from '@/automations/model'
import { entitiesOf } from '@/scenes/model'
import type { SceneSummary } from '@/scenes/types'
import { useScenes } from '@/stores/scenes'
import { useHass } from '@/stores/hass'
import { aroundLink, locale, t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const store = useScenes()
const hass = useHass()
const router = useRouter()
const q = ref('')
const ui = useUi()
const busy = useBusy()
const external = computed(() => hass.entityList.filter(e => e.entity_id.startsWith('scene.') && !store.list.some(s => s.entity_id === e.entity_id)).sort((a, b) => name(a.entity_id).localeCompare(name(b.entity_id))))
const shownExternal = computed(() => external.value.filter(e => `${name(e.entity_id)} ${e.entity_id}`.toLowerCase().includes(q.value.trim().toLowerCase())))

onMounted(() => Promise.all([store.refresh(), store.loadTrash()]))
watch(() => hass.conn, () => Promise.all([store.refresh(), store.loadTrash()]))

const name = (eid: string) => (hass.entities[eid]?.attributes.friendly_name as string | undefined) ?? eid
const shown = computed(() => {
  const s = q.value.trim().toLowerCase()
  const all = [...store.list].sort((a, b) => (a.config.name || a.id).localeCompare(b.config.name || b.id))
  return s ? all.filter((x) => `${x.config.name ?? ''} ${x.id} ${entitiesOf(x.config).map(([e]) => `${e} ${name(e)}`).join(' ')}`.toLowerCase().includes(s)) : all
})

function summary(s: SceneSummary): string {
  const ids = entitiesOf(s.config).map(([e]) => name(e))
  const head = ids.slice(0, 3).join(', ')
  return ids.length > 3 ? t('sc.and_more', { names: head, count: ids.length - 3 }) : head
}
const none = computed(() => aroundLink(t('sc.none')))
/** Starting points made from what the house has, while it has only a few scenes. */
const ideas = computed(() => {
  if (store.loading || store.list.length >= 3) return []
  const taken = new Set(store.list.map((s) => s.config.name))
  const { groups, ungrouped } = hass.areaGroups
  return sceneIdeas({ areas: hass.areas, groups, ungrouped }).filter((i) => !taken.has(i.title)).slice(0, MAX_IDEAS)
})
</script>

<template>
  <div class="page">
    <header class="head">
      <div>
        <h1>{{ t('nav.scenes') }}<NewPip id="scenes" /></h1>
        <p class="sub">{{ t('sc.sub') }}</p>
      </div>
      <RouterLink v-if="store.supported !== false" to="/scenes/new" class="btn btn-primary"><Icon name="plus" :size="18" />{{ t('sc.new') }}</RouterLink>
    </header>

    <div v-if="store.supported === false" class="unsupported">
      <Icon name="list" :size="28" />
      <div>
        <h2>{{ t('sc.unsupported_title') }}</h2>
        <p>{{ t('sc.unsupported') }}</p>
      </div>
    </div>

    <template v-else>
      <label v-if="store.list.length + external.length > 6" class="searchbox">
        <Icon name="search" :size="18" />
        <span class="visually-hidden">{{ t('sc.search') }}</span>
        <input v-model="q" type="search" class="sinput" :placeholder="t('sc.search')" />
      </label>

      <ul class="list">
        <li v-for="s in shown" :key="s.id" class="item" :data-scene="s.id">
          <button v-busy="busy.is(s.id)" type="button" class="btn btn-small" :aria-label="t('sc.activate_named', { name: s.config.name || s.id })" @click="busy.run(s.id, () => store.activate({ entity_id: s.entity_id, name: s.config.name }))">
            <Icon name="sparkle" :size="14" />{{ t('sc.activate') }}
          </button>
          <button type="button" class="main" @click="router.push(`/scenes/${s.id}`)">
            <span class="alias">{{ s.config.name || s.id }}</span>
            <span class="desc">{{ summary(s) }}</span>
          </button>
          <span class="pill">{{ t('sc.entities', { count: entitiesOf(s.config).length }) }}</span>
          <span class="when" :title="store.lastActivated(s) ? new Date(store.lastActivated(s)!).toLocaleString(locale) : ''">{{ store.lastActivated(s) ? t('sc.activated', { when: ago(store.lastActivated(s)) }) : t('sc.not_activated') }}</span>
        </li>
        <li v-if="!store.list.length && !external.length && !store.loading" class="none">
          {{ none[0] }}<RouterLink to="/scenes/new" class="link">{{ t('sc.make_first') }}</RouterLink>{{ none[1] }}
        </li>
      </ul>
      <h2 v-if="shownExternal.length">{{ t('mqtt_actions.device_scenes') }}</h2>
      <ul class="list">
        <li v-for="e in shownExternal" :key="e.entity_id" class="item" :data-scene="e.entity_id">
          <SceneExtras :entity="e" />
          <button type="button" class="main" @click="ui.openEntity(e.entity_id)"><span class="alias">{{ name(e.entity_id) }}</span></button>
          <span class="when">{{ Number.isFinite(Date.parse(e.state)) ? t('sc.activated', { when: ago(e.state) }) : t('sc.not_activated') }}</span>
        </li>
      </ul>
      <IdeaList :ideas="ideas" :sub="t('si.sub')" pip="automation-ideas" path="/scenes/new" testid="scene-ideas" />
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
@media (max-width: 520px) {
  /* Two lines of description on a phone, not a third of one. */
  .desc {
    white-space: normal;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }
  .item {
    grid-template-columns: auto minmax(0, 1fr);
  }
  .pill {
    display: none;
  }
}
</style>
