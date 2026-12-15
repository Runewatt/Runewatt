<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { RouterLink, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import RecentlyDeleted from '@/components/RecentlyDeleted.vue'
import ModeSwitcher from '@/components/automations/ModeSwitcher.vue'
import ReviewSheet from '@/components/automations/ReviewSheet.vue'
import WhyPanel from '@/components/automations/WhyPanel.vue'
import { ago, missingItems, missingText } from '@/automations/model'
import { MAX_IDEAS, automationIdeas } from '@/automations/ideas'
import type { AutomationSummary } from '@/automations/types'
import { useAutomations } from '@/stores/automations'
import { useHass } from '@/stores/hass'
import { aroundLink, common, locale, t } from '@/i18n'
import { useBusy } from '@/composables/busy'

const store = useAutomations()
const hass = useHass()
const router = useRouter()
const reviewing = ref<string | null>(null)
const q = ref('')

onMounted(() => Promise.all([store.refresh(), store.loadTrash()]))
watch(() => hass.conn, () => Promise.all([store.refresh(), store.loadTrash()]))

/** Drafts an agent proposed, and changes saved over live automations through the API. */
const toReview = computed(() => store.list.filter((a) => a.proposed || (a.pending && a.live && (a.edited.via === 'mcp' || a.edited.via === 'rest'))))
const shown = computed(() => {
  const s = q.value.trim().toLowerCase()
  const all = store.list.filter((a) => !toReview.value.includes(a))
  return s ? all.filter((a) => `${a.alias} ${a.description} ${a.id}`.toLowerCase().includes(s)) : all
})

function state(a: AutomationSummary): { text: string; pill: string } | null {
  if (!a.live) return { text: t('au.not_live'), pill: 'pill-danger' }
  if (missingItems(a.missing).length) return { text: t('au.needs_attention'), pill: 'pill-warn' }
  if (a.pending) return { text: t('au.unsaved'), pill: 'pill-warn' }
  if (a.running) return { text: t('ls.running'), pill: 'pill-accent' }
  // Plain on or off: the switch beside it already says so.
  return null
}
const onOff = (on: boolean) => common(on ? 'state.on' : 'state.off') ?? (on ? 'On' : 'Off')
const none = computed(() => aroundLink(t('au.none')))
/** Starting points made from what the house has, while it has only a few automations. An idea
 *  someone already saved under its own name isn't offered again. */
const ideas = computed(() => {
  if (store.loading || store.list.length >= 5) return []
  const taken = new Set(store.list.map((a) => a.alias))
  const { groups, ungrouped } = hass.areaGroups
  return automationIdeas({ areas: hass.areas, groups, ungrouped }).filter((i) => !taken.has(i.title)).slice(0, MAX_IDEAS)
})

const busy = useBusy()
/** Where a switch is going while the server takes it. */
const flips = reactive(new Map<string, boolean>())
const isOn = (a: AutomationSummary) => flips.get(a.id) ?? a.enabled
function setEnabled(a: AutomationSummary) {
  const want = !a.enabled
  return busy.run(`en:${a.id}`, async () => {
    flips.set(a.id, want)
    try {
      // Keep the new position until the refreshed list arrives.
      if (await store.setEnabled(a.id, want)) a.enabled = want
    } finally {
      flips.delete(a.id)
    }
  })
}

async function done() {
  reviewing.value = null
  await store.refresh()
}
</script>

<template>
  <div class="page">
    <header class="head">
      <div>
        <h1>{{ t('nav.automations') }}<NewPip id="tag-trigger" /></h1>
        <p class="sub">{{ t('au.sub') }}</p>
      </div>
      <RouterLink v-if="store.supported !== false" to="/automations/new" class="btn btn-primary"><Icon name="plus" :size="18" />{{ t('au.new') }}</RouterLink>
    </header>

    <ModeSwitcher class="mode-row" />

    <div v-if="store.supported === false" class="unsupported">
      <Icon name="bolt" :size="28" />
      <div>
        <h2>{{ t('au.unsupported_title') }}</h2>
        <p>{{ t('au.unsupported') }}</p>
      </div>
    </div>

    <template v-else>
      <section v-if="toReview.length" class="queue" aria-labelledby="queue-h">
        <h2 id="queue-h"><Icon name="shield" :size="20" />{{ t('au.review_title') }} <span class="count">{{ toReview.length }}</span></h2>
        <ul>
          <li v-for="a in toReview" :key="a.id" class="proposal">
            <div>
              <p class="alias">{{ a.alias || a.id }}</p>
              <p class="meta">
                {{ t(a.proposed ? 'au.proposed_new' : 'au.proposed_change', { user: a.edited.user_name, token: a.edited.token_name, when: ago(a.edited.at) }) }}
                {{ t(a.proposed ? 'au.stays_off' : 'au.keeps_running') }}
              </p>
            </div>
            <button type="button" class="btn btn-small btn-primary" @click="reviewing = a.id">{{ t('au.review') }}</button>
          </li>
        </ul>
      </section>

      <label v-if="store.list.length > 6" class="searchbox">
        <Icon name="search" :size="18" />
        <span class="visually-hidden">{{ t('au.search') }}</span>
        <input v-model="q" type="search" class="sinput" :placeholder="t('au.search')" />
      </label>

      <ul class="list">
        <li v-for="a in shown" :key="a.id" class="row" :class="{ off: !isOn(a) }">
          <button
            type="button"
            class="switch"
            role="switch"
            :aria-checked="isOn(a)"
            :disabled="!a.live"
            :aria-label="`${a.alias}: ${onOff(isOn(a))}`"
            :aria-busy="busy.is(`en:${a.id}`) || undefined"
            :title="a.live ? '' : t('au.fix_first')"
            @click="setEnabled(a)"
          >
            <span class="knob"><span class="busy-spinner" :class="{ on: busy.is(`en:${a.id}`) }" aria-hidden="true"></span></span>
          </button>
          <button type="button" class="main" @click="router.push(`/automations/${a.id}`)">
            <span class="alias">{{ a.alias || a.id }}</span>
            <span v-if="a.description" class="desc">{{ a.description }}</span>
          </button>
          <span v-if="state(a)" class="pill" :class="state(a)!.pill" :title="missingText(a.missing)">{{ state(a)!.text }}</span><span v-else></span>
          <span class="when" :title="a.last_triggered ? new Date(a.last_triggered).toLocaleString(locale) : ''">{{ a.last_triggered ? t('ls.ran', { when: ago(a.last_triggered) }) : t('ls.not_run') }}</span>
        </li>
        <li v-if="!store.list.length && !store.loading" class="none">
          {{ none[0] }}<RouterLink to="/automations/new" class="link">{{ t('au.make_first') }}</RouterLink>{{ none[1] }}
        </li>
      </ul>
      <section v-if="ideas.length" class="ideas" aria-labelledby="ideas-h" data-testid="automation-ideas">
        <h2 id="ideas-h">{{ t('ai.title') }}<NewPip id="automation-ideas" /></h2>
        <p class="sub">{{ t('ai.sub') }}</p>
        <ul>
          <li v-for="i in ideas" :key="i.key">
            <RouterLink class="idea" :to="{ path: '/automations/new', query: { idea: i.key } }" :data-testid="`idea-${i.key}`">
              <span class="ico"><Icon :name="i.icon" :size="20" /></span>
              <span class="txt">
                <span class="title">{{ i.title }}</span>
                <span class="detail">{{ i.detail }}</span>
              </span>
              <span class="go">{{ t('ai.try') }}<Icon name="chevron" :size="16" /></span>
            </RouterLink>
          </li>
        </ul>
      </section>
      <RecentlyDeleted :items="store.trashed" @restore="store.restore" @purge="store.purge" />
      <WhyPanel v-if="store.list.length" />
    </template>

    <ReviewSheet :id="reviewing" @close="reviewing = null" @done="done" />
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
.mode-row {
  margin: 22px 0 18px;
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
.queue {
  margin-bottom: 22px;
  padding: 16px 18px;
  border-radius: var(--radius-m);
  background: color-mix(in oklab, var(--accent) 10%, var(--surface));
  border: 1px solid color-mix(in oklab, var(--accent) 35%, var(--line));
}
.queue h2 {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-l);
  margin-bottom: 10px;
}
.count {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.queue ul {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
}
.proposal {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 12px 14px;
  border-radius: var(--radius-s);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
}
.meta {
  font-size: var(--t-s);
  color: var(--ink-muted);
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
.row {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto 130px;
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
.row.off .alias {
  color: var(--ink-muted);
}
.when {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  text-align: right;
}
.switch {
  width: 46px;
  height: 28px;
  border-radius: var(--radius-pill);
  background: var(--control-off);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--control-edge);
  position: relative;
  flex: none;
  transition: background-color 200ms;
}
.switch[aria-checked='true'] {
  background: var(--switch-on-bg);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--switch-on-edge), var(--control-glow, 0 0 transparent);
}
.switch[disabled] {
  opacity: 0.4;
}
.knob {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 22px;
  height: 22px;
  border-radius: var(--radius-dot);
  background: var(--control-knob);
  color: var(--control-off);
  display: grid;
  place-items: center;
  font-size: 14px;
  transition: transform 220ms var(--ease-spring);
}
.switch[aria-checked='true'] .knob {
  transform: translateX(18px);
  background: var(--switch-on-knob);
  color: var(--control-on);
  box-shadow: var(--knob-glow, none);
}
.ideas {
  margin-top: 28px;
}
.ideas h2 {
  font-size: var(--t-l);
}
.ideas ul {
  list-style: none;
  margin: 14px 0 0;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 340px), 1fr));
  gap: 10px;
}
.idea {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  grid-template-rows: 1fr auto;
  column-gap: 12px;
  row-gap: 10px;
  height: 100%;
  padding: 14px 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
  color: inherit;
  text-decoration: none;
  transition: border-color 0.15s;
}
.idea:hover {
  border-color: color-mix(in oklab, var(--accent) 55%, var(--line));
}
.idea .ico {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: 50%;
  background: color-mix(in oklab, var(--accent) 14%, transparent);
  color: var(--accent);
}
.idea .txt {
  display: grid;
  gap: 3px;
  align-content: start;
}
.idea .title {
  font-weight: 650;
}
.idea .detail {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.idea .go {
  grid-column: 2;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--link);
  font-weight: 600;
  font-size: var(--t-s);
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
