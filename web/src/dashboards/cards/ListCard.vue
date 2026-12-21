<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { t } from '@/i18n'
import { domainOf, entityName, isActive, relativeTime, stateLabel, stateWord } from '@/utils/entity'
import { useNow } from '@/composables/useNow'
import { changesIn, gone, type Change } from '@/history/changes'
import { TOGGLE_DOMAINS } from '../model'
import type { IconName } from '@/components/icons'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const rows = computed(() => {
  const all = (props.card.entities ?? []).map((id) => ({ id, e: hass.entities[id] }))
  // Like Lovelace's entity-filter: show only the rows that match, live.
  switch (props.card.options?.filter) {
    case 'active':
      return all.filter((r) => r.e && isActive(r.e))
    case 'inactive':
      return all.filter((r) => r.e && !isActive(r.e) && r.e.state !== 'unavailable')
    case 'unavailable':
      return all.filter((r) => !r.e || r.e.state === 'unavailable' || r.e.state === 'unknown')
    default:
      return all
  }
})
// A quiet house: the last few real changes among the rows (restarts left out), so the card says
// what happened lately rather than standing empty. Read from the day's history once things are
// quiet, then kept up as they change.
const now = useNow(30_000)
const recentN = computed(() => props.card.options?.recent ?? 0)
const quiet = computed(() => recentN.value > 0 && !rows.value.length)
const lately = ref<Change[]>([])
async function loadLately() {
  const ids = props.card.entities ?? []
  const series = await hass.fetchHistories(ids, 24)
  if (!quiet.value) return
  lately.value = ids.flatMap((id) => changesIn(id, series[id] ?? []))
}
watch(quiet, (q) => { if (q) void loadLately() }, { immediate: true })
watch(
  () => (props.card.entities ?? []).map((id) => hass.entities[id]?.state ?? ''),
  (states, before) => {
    if (!quiet.value || !before) return
    ;(props.card.entities ?? []).forEach((id, i) => {
      const s = states[i]!
      if (s !== before[i] && s) lately.value = [...lately.value, { id, t: Date.now(), s }]
    })
  },
)
const recent = computed(() =>
  quiet.value
    ? [...lately.value]
        .filter((c) => !gone(c.s) && hass.entities[c.id])
        .sort((a, b) => b.t - a.t)
        // One row a thing, its latest change: a sensor that went on and off again isn't two stories.
        .filter((c, i, all) => all.findIndex((o) => o.id === c.id) === i)
        .slice(0, recentN.value)
        .map((c) => ({ ...c, e: hass.entities[c.id]! }))
    : [],
)
const ICON: Record<string, IconName> = { light: 'bulb', switch: 'power', fan: 'sparkle', sensor: 'gauge', binary_sensor: 'motion', lock: 'lock', cover: 'blinds', climate: 'thermostat', media_player: 'speaker' }

function toggle(id: string, on: boolean) {
  hass.callService(domainOf(id), 'toggle', undefined, { entity_id: id }, { optimistic: { entity_id: id, state: on ? 'off' : 'on' } }).catch(() => {})
}
</script>

<template>
  <div class="dcard list">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <ul v-if="rows.length">
      <li v-for="r in rows" :key="r.id">
        <span class="ic" :class="{ on: r.e?.state === 'on' }"><Icon :name="ICON[domainOf(r.id)] ?? 'dot'" :size="17" /></span>
        <button class="name" type="button" @click="ui.openEntity(r.id)">{{ r.e ? entityName(r.e) : r.id }}</button>
        <button
          v-if="r.e && TOGGLE_DOMAINS.includes(domainOf(r.id))"
          class="mini"
          :class="{ on: r.e.state === 'on' }"
          type="button"
          role="switch"
          :aria-checked="r.e.state === 'on'"
          :aria-label="`${entityName(r.e)}`"
          @click="toggle(r.id, r.e.state === 'on')"
        >
          <span></span>
        </button>
        <span v-else class="st">{{ r.e ? stateLabel(r.e) : stateWord('unavailable') }}</span>
      </li>
    </ul>
    <template v-if="recent.length">
      <p class="quiet">{{ card.options?.empty || t('cm.nothing') }}<NewPip id="home-lately" /></p>
      <ul class="lately" :aria-label="t('cm.lately')">
        <li v-for="c in recent" :key="`${c.id}-${c.t}`">
          <span class="ic"><Icon :name="ICON[domainOf(c.id)] ?? 'dot'" :size="17" /></span>
          <button class="name" type="button" @click="ui.openEntity(c.id)">{{ entityName(c.e) }}</button>
          <span class="st">{{ stateLabel({ ...c.e, state: c.s }) }}, {{ relativeTime(new Date(c.t).toISOString(), now) }}</span>
        </li>
      </ul>
    </template>
    <p v-else-if="!rows.length" class="empty">{{ card.options?.empty || t('cm.nothing') }}</p>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
ul {
  list-style: none;
  display: grid;
  gap: 2px;
}
li {
  position: relative;
  display: grid;
  grid-template-columns: auto 1fr auto;
  align-items: center;
  gap: 10px;
  min-height: 40px;
}
/* The whole row opens the thing, not just its name's line of text; a finger finds it. */
.name::after {
  content: '';
  position: absolute;
  inset: 0;
}
.mini {
  position: relative;
  z-index: 1;
}
/* The switch takes taps from the row's height around it. */
.mini::before {
  content: '';
  position: absolute;
  inset: -9px -6px;
}
.ic {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.ic.on {
  background: var(--lit);
  color: var(--lit-ink);
}
.name {
  text-align: left;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.empty {
  margin: auto 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
  text-align: center;
}
.quiet {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin-bottom: 4px;
}
.list {
  container-type: inline-size;
}
.lately {
  margin: 0;
  padding: 0;
}
/* A narrow card (a phone): when it happened goes under the name rather than cutting it short. */
@container (max-width: 380px) {
  .lately li {
    grid-template-columns: auto 1fr;
    row-gap: 0;
  }
  .lately .st {
    grid-column: 2;
    font-size: var(--t-xs);
  }
  .lately .ic {
    grid-row: span 2;
  }
}
.lately .name {
  font-weight: var(--weight-body);
}
.st {
  white-space: nowrap;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.mini {
  width: 38px;
  height: 22px;
  border-radius: var(--radius-pill);
  background: var(--surface-3);
  padding: 2px;
}
.mini span {
  display: block;
  width: 18px;
  height: 18px;
  border-radius: var(--radius-dot);
  background: var(--ink-muted);
  transition: transform calc(200ms * var(--motion-k, 1)) var(--ease-spring);
}
.mini.on {
  background: var(--on);
}
.mini.on span {
  transform: translateX(16px);
  background: var(--surface-solid);
}
</style>
