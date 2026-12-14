<script setup lang="ts">
// Every battery in the home, emptiest first: battery-level sensors (%) and battery-low binary
// sensors, with the ones that stopped reporting on their own, since a flat battery is the usual
// reason a sensor goes quiet.
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useNow } from '@/composables/useNow'
import { domainOf, entityName, relativeTime } from '@/utils/entity'
import type { HassEntity } from '@/ha/types'

/** At or below this a battery is low. */
const LOW = 20

const hass = useHass()
const ui = useUi()
const now = useNow(60_000)

interface Row {
  e: HassEntity
  name: string
  area?: string
  /** 0-100, or null for a battery-low flag. */
  level: number | null
  low: boolean
  charging: boolean
}

/** "Front door lock battery" reads as "Front door lock" on a page that is all batteries. */
function shortName(name: string): string {
  const short = name.replace(/[\s:-]*battery(\s+level)?$/i, '').trim()
  return short || name
}

const hidden = computed(() => new Set(hass.registry.filter((r) => r.hidden_by || r.disabled_by).map((r) => r.entity_id)))

const rows = computed(() => {
  const out: { low: Row[]; fine: Row[]; silent: Row[] } = { low: [], fine: [], silent: [] }
  for (const e of hass.entityList) {
    if (e.attributes.device_class !== 'battery' || hidden.value.has(e.entity_id)) continue
    const domain = domainOf(e.entity_id)
    if (domain !== 'sensor' && domain !== 'binary_sensor') continue
    const area = hass.areaName(e.entity_id)
    const row: Row = { e, name: shortName(entityName(e, area)), area, level: null, low: false, charging: false }
    if (e.state === 'unavailable' || e.state === 'unknown') {
      out.silent.push(row)
      continue
    }
    if (domain === 'binary_sensor') {
      row.low = e.state === 'on'
    } else {
      const n = Number(e.state)
      if (!Number.isFinite(n)) continue
      row.level = Math.max(0, Math.min(100, n))
      row.low = row.level <= LOW
      row.charging = e.attributes.battery_charging === true || e.attributes.charging === true
    }
    ;(row.low ? out.low : out.fine).push(row)
  }
  // Emptiest first; flags (no level) after levels.
  const order = (a: Row, b: Row) => (a.level ?? 101) - (b.level ?? 101) || a.name.localeCompare(b.name)
  out.low.sort(order)
  out.fine.sort(order)
  out.silent.sort((a, b) => a.e.last_changed.localeCompare(b.e.last_changed))
  return out
})

const groups = computed(() =>
  [
    { id: 'low', title: t('bat.low'), rows: rows.value.low },
    { id: 'silent', title: t('bat.silent'), rows: rows.value.silent, hint: t('bat.silent_hint') },
    { id: 'fine', title: t('bat.fine'), rows: rows.value.fine },
  ].filter((g) => g.rows.length),
)

function tone(r: Row): string {
  if (r.level === null) return r.low ? 'critical' : 'good'
  if (r.level <= 10) return 'critical'
  if (r.level <= LOW) return 'warning'
  return 'good'
}
</script>

<template>
  <div class="batteries">
    <p v-if="!groups.length" class="none card">{{ t('bat.none') }}</p>
    <section v-for="g in groups" :key="g.id" class="card" :data-group="g.id" :aria-labelledby="`bat-${g.id}`">
      <h2 :id="`bat-${g.id}`">
        {{ g.title }} <span class="n">{{ g.rows.length }}</span>
        <NewPip v-if="g.id === groups[0]?.id" id="batteries" />
      </h2>
      <p v-if="g.hint" class="hint">{{ g.hint }}</p>
      <ul class="list">
        <li v-for="r in g.rows" :key="r.e.entity_id" :data-entity="r.e.entity_id">
          <button type="button" class="row" @click="ui.openEntity(r.e.entity_id)">
            <span class="who">
              <span class="name">{{ r.name }}</span>
              <span v-if="r.area" class="area">{{ r.area }}</span>
            </span>
            <template v-if="g.id === 'silent'">
              <span class="since">{{ t('bat.since', { when: relativeTime(r.e.last_changed, now) }) }}</span>
            </template>
            <template v-else-if="r.level !== null">
              <span class="meter" :data-tone="tone(r)" aria-hidden="true"><span :style="{ width: `${Math.max(r.level, 3)}%` }"></span></span>
              <span class="level">
                <Icon v-if="r.charging" name="mdi:lightning-bolt" :size="14" :aria-label="t('bat.charging')" />{{ Math.round(r.level) }}%
              </span>
            </template>
            <span v-else class="flag" :data-tone="tone(r)">{{ r.low ? t('bat.low') : t('bat.ok') }}</span>
          </button>
        </li>
      </ul>
    </section>
  </div>
</template>

<style scoped>
.batteries {
  display: grid;
  gap: 20px;
}
.card {
  display: grid;
  gap: 8px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  font-size: var(--t-l);
  display: flex;
  align-items: center;
  gap: 8px;
}
.n {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-weight: var(--weight-label);
  font-variant-numeric: tabular-nums;
}
.hint,
.none {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li + li {
  border-top: var(--outline);
}
.row {
  width: 100%;
  display: grid;
  grid-template-columns: minmax(0, 1fr) clamp(56px, 20vw, 160px) 48px;
  align-items: center;
  gap: 12px;
  padding: 10px 0;
  text-align: start;
  color: inherit;
}
.row:hover .name {
  text-decoration: underline;
}
.who {
  display: grid;
  min-width: 0;
}
.name {
  font-weight: calc(var(--weight-label) + 50);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.area,
.since {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.since,
.flag {
  grid-column: 2 / 4;
  justify-self: end;
}
.meter {
  height: 8px;
  border-radius: var(--radius-pill);
  background: color-mix(in srgb, var(--ink) 12%, transparent);
  overflow: hidden;
}
.meter > span {
  display: block;
  height: 100%;
  border-radius: var(--radius-pill);
  background: var(--tone);
}
[data-tone='good'] {
  --tone: var(--state-locked);
}
[data-tone='warning'] {
  --tone: var(--warn);
}
[data-tone='critical'] {
  --tone: var(--danger);
}
.level {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  gap: 2px;
  font-variant-numeric: tabular-nums;
  font-weight: calc(var(--weight-label) + 50);
}
.flag {
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  padding: 2px 10px;
  border-radius: var(--radius-pill);
  color: var(--tone);
  background: color-mix(in srgb, var(--tone) 14%, transparent);
}
@media (max-width: 520px) {
  .card {
    padding: 16px 18px;
  }
  .row {
    gap: 10px;
  }
}
@media (forced-colors: active) {
  .meter > span {
    background: CanvasText;
  }
}
</style>
