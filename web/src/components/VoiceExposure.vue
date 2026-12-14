<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { markSeen } from '@/news'
import { entityName, prettyObjectId } from '@/utils/entity'
import { t } from '@/i18n'

// Settings › Voice: what voice can use (docs/voice.md, "What voice may do"), all in one list, as
// HA's `homeassistant/expose_entity/list` gives it. Searching finds the rest, to let voice use
// them; each switch is HA's `homeassistant/expose_entity`. Only admins see the list.

/** How many search results to show at once. */
const MAX_FOUND = 50

const hass = useHass()
const toasts = useToasts()

const exposed = ref<Record<string, boolean>>({})
const loaded = ref(false)
const loadError = ref('')
const query = ref('')
const busy = ref<string | null>(null)

const why = (e: unknown) => (e instanceof Error ? e.message : String(e))

async function load() {
  try {
    const r = await hass.conn!.sendMessagePromise<{ exposed_entities: Record<string, { conversation?: boolean }> }>({ type: 'homeassistant/expose_entity/list' })
    exposed.value = Object.fromEntries(Object.entries(r.exposed_entities).map(([id, a]) => [id, !!a.conversation]))
    loadError.value = ''
  } catch (e) {
    loadError.value = why(e)
  } finally {
    loaded.value = true
  }
}
onMounted(load)

interface Row {
  id: string
  name: string
  area: string
  on: boolean
  /** Voice asks "are you sure?" before doing what this opens or turns off. */
  asks: boolean
}

function rowOf(id: string): Row {
  const e = hass.entities[id]
  const area = hass.areaName(id) ?? ''
  const domain = id.split('.')[0] ?? ''
  const cls = e?.attributes.device_class
  const asks = domain === 'lock' || domain === 'alarm_control_panel' || (domain === 'cover' && ['garage', 'gate', 'door'].includes(String(cls)))
  return { id, name: e ? entityName(e, area) : prettyObjectId(id), area, on: !!exposed.value[id], asks }
}

const byPlace = (a: Row, b: Row) => (a.area || '￿').localeCompare(b.area || '￿') || a.name.localeCompare(b.name)

const total = computed(() => Object.keys(exposed.value).length)
const using = computed(() => Object.keys(exposed.value).filter((id) => exposed.value[id]))
const words = computed(() => query.value.trim().toLowerCase().split(/\s+/).filter(Boolean))
/** Matching search, or else everything voice can use. */
const found = computed(() => {
  if (!words.value.length) return null
  const rows = Object.keys(exposed.value)
    .map(rowOf)
    .filter((r) => {
      const text = `${r.name} ${r.area} ${r.id}`.toLowerCase()
      return words.value.every((w) => text.includes(w))
    })
    .sort(byPlace)
  return { rows: rows.slice(0, MAX_FOUND), more: Math.max(0, rows.length - MAX_FOUND) }
})
const rows = computed(() => found.value?.rows ?? using.value.map(rowOf).sort(byPlace))

async function expose(r: Row, box: HTMLInputElement) {
  // One change at a time; the switch shows the new choice at once and a spinner beside it until it's saved.
  if (busy.value) {
    box.checked = r.on
    return
  }
  const on = box.checked
  busy.value = r.id
  markSeen('voice-exposure')
  try {
    await hass.conn!.sendMessagePromise({ type: 'homeassistant/expose_entity', assistants: ['conversation'], entity_ids: [r.id], should_expose: on })
    await load()
    // A hidden or disabled entity keeps the choice, but voice still can't see it.
    if (on && !exposed.value[r.id]) toasts.push(t('ve.hidden', { name: r.name }), 'error')
  } catch (e) {
    toasts.push(why(e), 'error')
  } finally {
    busy.value = null
  }
}
</script>

<template>
  <section class="card" :aria-label="t('ve.title')">
    <h2>{{ t('ve.title') }}<NewPip id="voice-exposure" /></h2>
    <p class="hint">
      {{ t('ve.intro') }}
    </p>
    <p v-if="loadError" class="err" role="alert">{{ loadError }}</p>
    <template v-else-if="loaded">
      <div class="search">
        <input v-model="query" class="input" type="search" :placeholder="t('ve.find_ph')" :aria-label="t('ve.find')" data-testid="exposure-search" />
        <span class="hint" data-testid="exposure-count">{{ t('ve.count', { using: using.length, total }) }}</span>
      </div>
      <p v-if="found && !found.rows.length" class="hint">{{ t('ve.no_match', { query: query.trim() }) }}</p>
      <p v-else-if="!found && !rows.length" class="hint">{{ t('ve.nothing') }}</p>
      <ul class="list" data-testid="exposure-list">
        <li v-for="r in rows" :key="r.id" :data-entity="r.id">
          <span class="what">
            <span class="name">{{ r.name }}</span>
            <span class="addr">{{ r.area ? `${r.area} · ` : '' }}{{ r.id }}</span>
          </span>
          <span v-if="r.asks && r.on" class="badge">{{ t('ve.asks') }}</span>
          <label class="switch">
            <input type="checkbox" role="switch" :checked="r.on" :aria-busy="busy === r.id || undefined" :aria-label="t('ve.can_use', { name: r.name })" @change="expose(r, $event.target as HTMLInputElement)" />
            <span class="track" aria-hidden="true"><span class="thumb"></span></span>
          </label>
          <span class="busy-spinner" :class="{ on: busy === r.id }" aria-hidden="true" />
        </li>
      </ul>
      <p v-if="found?.more" class="hint">{{ t('ve.more', { count: found.more }) }}</p>
    </template>
  </section>
</template>

<style scoped>
.card {
  display: grid;
  gap: 12px;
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
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.err {
  margin: 0;
  color: var(--danger);
  font-size: var(--t-s);
}
.search {
  display: flex;
  align-items: center;
  gap: 12px;
}
.search .input {
  flex: 1;
  min-width: 0;
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 0;
  border-top: var(--outline);
}
.what {
  flex: 1;
  min-width: 0;
  display: grid;
  gap: 2px;
}
.name {
  font-weight: var(--weight-label);
}
.addr {
  color: var(--ink-muted);
  font-size: var(--t-s);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.badge {
  padding: 2px 10px;
  border-radius: var(--radius-pill);
  background: var(--accent-soft);
  font-size: var(--t-s);
}
.switch {
  display: inline-flex;
  align-items: center;
  min-height: 40px;
  cursor: pointer;
}
.switch input {
  position: absolute;
  opacity: 0;
  width: 1px;
  height: 1px;
}
.track {
  position: relative;
  flex: none;
  width: 46px;
  height: 28px;
  border-radius: var(--radius-pill);
  background: var(--control-off);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--control-edge);
  transition: background-color 160ms, box-shadow 160ms;
}
.thumb {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 22px;
  height: 22px;
  border-radius: var(--radius-dot);
  background: var(--control-knob);
  transition: transform 180ms var(--ease-spring);
}
.switch:has(input:disabled) {
  opacity: 0.5;
  cursor: default;
}
.switch input:checked + .track {
  background: var(--switch-on-bg);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--switch-on-edge), var(--control-glow, 0 0 transparent);
}
.switch input:checked + .track .thumb {
  transform: translateX(18px);
  background: var(--switch-on-knob);
  box-shadow: var(--knob-glow, none);
}
.switch input:focus-visible + .track {
  outline: var(--focus-w, 2.5px) var(--focus-style, solid) var(--focus);
  outline-offset: 3px;
}
</style>
