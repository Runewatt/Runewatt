<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, iconFor, relativeTime } from '@/utils/entity'
import { changedBy, type ActivityEntry } from '@/tokens/activity'
import { changesIn } from '@/history/changes'

interface Entry {
  id: string
  t: number
  s: string
}

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const ids = computed(() => props.card.entities ?? [])
const hours = computed(() => props.card.options?.hours ?? 24)
const limit = computed(() => props.card.options?.limit ?? 12)
const loaded = ref<Entry[]>([])
const tick = ref(Date.now())

async function load() {
  const want = ids.value
  const series = await hass.fetchHistories(want, hours.value)
  if (want !== ids.value) return
  // Changes of state, without the restarts (see history/changes.ts).
  loaded.value = want.flatMap((id) => changesIn(id, series[id] ?? []))
}
onMounted(load)
watch([ids, hours], load)

// Who made each change, from the activity log (nothing for tokens without history:read, such
// as share links).
const activity = ref<ActivityEntry[]>([])
let fetching: ReturnType<typeof setTimeout> | undefined
function loadActivity() {
  clearTimeout(fetching)
  fetching = setTimeout(async () => {
    const c = hass.conn
    if (!c || !ids.value.length) return
    const since = new Date(Date.now() - hours.value * 3600_000).toISOString()
    try {
      const all = await c.sendMessagePromise<ActivityEntry[]>({ type: 'runewatt/activity/list', since, limit: 500 })
      const want = new Set(ids.value)
      activity.value = all.filter((e) => e.kind === 'state_changed' && want.has(e.entity_id ?? ''))
    } catch {
      activity.value = []
    }
  }, 400)
}
watch(loaded, loadActivity)
function byWhom(id: string, t: number, s: string): string {
  const e = activity.value.find((a) => a.entity_id === id && a.to === s && Math.abs(Date.parse(a.time) - t) < 2000)
  return e ? changedBy(e) : ''
}

// Live changes are added as they happen.
watch(
  () => ids.value.map((id) => `${id}=${hass.entities[id]?.state}`).join(),
  (_now, before) => {
    tick.value = Date.now()
    if (!before) return
    const prev = new Map(before.split(',').map((p) => p.split('=') as [string, string]))
    for (const id of ids.value) {
      const s = hass.entities[id]?.state
      if (s !== undefined && prev.get(id) !== s) loaded.value = [...loaded.value, { id, t: Date.now(), s }]
    }
  },
)

function say(id: string, s: string): string {
  const e = hass.entities[id]
  const dc = String(e?.attributes.device_class ?? '')
  const d = id.split('.')[0]
  if (d === 'binary_sensor') {
    if (dc === 'motion' || dc === 'occupancy') return s === 'on' ? 'detected motion' : 'cleared'
    if (dc === 'door' || dc === 'window' || dc === 'garage_door' || dc === 'opening') return s === 'on' ? 'opened' : 'closed'
  }
  // An event entity's state is when it last fired; only the latest one still knows its type.
  if (d === 'event') {
    if (dc === 'doorbell') return 'rang'
    const kind = s === e?.state ? String(e?.attributes.event_type ?? '').replace(/_/g, ' ') : ''
    if (!kind) return 'went off'
    return kind === 'motion' ? 'saw motion' : `saw ${/^[aeiou]/.test(kind) ? 'an' : 'a'} ${kind}`
  }
  if (d === 'lock') return s === 'locked' ? 'locked' : s === 'unlocked' ? 'unlocked' : s
  if (d === 'cover') return s
  if (d === 'alarm_control_panel') return s.replace(/_/g, ' ')
  if (s === 'on' || s === 'off') return `turned ${s}`
  return `changed to ${s}`
}
const rows = computed(() =>
  [...loaded.value]
    .sort((a, b) => b.t - a.t)
    .slice(0, limit.value)
    .map((r) => ({ ...r, e: hass.entities[r.id], by: byWhom(r.id, r.t, r.s) })),
)
</script>

<template>
  <div class="dcard logbook">
    <span class="dcard-title">{{ card.title || t('ct.logbook') }}</span>
    <ol v-if="rows.length">
      <li v-for="r in rows" :key="`${r.id}-${r.t}`">
        <span class="ic"><Icon :name="r.e ? iconFor(r.e) : 'dot'" :size="16" /></span>
        <span class="what">
          <button type="button" class="who" @click="ui.openEntity(r.id)">{{ r.e ? entityName(r.e) : r.id }}</button>
          {{ say(r.id, r.s) }}<template v-if="r.by"> {{ r.by }}</template>
        </span>
        <time class="when" :datetime="new Date(r.t).toISOString()">{{ relativeTime(new Date(r.t).toISOString(), tick) }}</time>
      </li>
    </ol>
    <p v-else class="dcard-state">{{ t('lbc.none', { count: hours }) }}</p>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
ol {
  list-style: none;
  display: grid;
  gap: 2px;
  overflow: auto;
  align-content: start;
}
li {
  display: grid;
  grid-template-columns: auto 1fr auto;
  align-items: center;
  gap: 10px;
  min-height: 34px;
  font-size: var(--t-s);
}
.ic {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.what {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--ink-muted);
}
.who {
  font-weight: var(--weight-strong);
  color: var(--ink);
}
/* The whole row opens the thing, not just its name; a finger finds it. */
li {
  position: relative;
}
.who::after {
  content: '';
  position: absolute;
  inset: 0;
}
.when {
  color: var(--ink-muted);
  font-size: var(--t-xs);
  font-variant-numeric: tabular-nums;
}
</style>
