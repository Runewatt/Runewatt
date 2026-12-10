<script setup lang="ts">
import IconPicker from '@/components/IconPicker.vue'
import { computed, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import type { AreaRegistryEntry } from '@/ha/types'

const hass = useHass()
const toasts = useToasts()
const name = ref('')
const icon = ref('')
const adding = ref(false)

const counts = computed(() => {
  const n: Record<string, number> = {}
  for (const e of hass.registry) if (e.area_id && !e.disabled_by) n[e.area_id] = (n[e.area_id] ?? 0) + 1
  return n
})
/** What the Entities page lists for each area: its own and its devices' entities. */
const shown = (id: string) => hass.areaGroups.groups.get(id)?.length ?? 0
const sorted = computed(() => [...hass.areas].sort((a, b) => a.name.localeCompare(b.name)))

async function add() {
  if (!name.value.trim()) return
  adding.value = true
  try {
    await hass.edit({ type: 'config/area_registry/create', name: name.value.trim(), ...(icon.value.trim() ? { icon: icon.value.trim() } : {}) })
    toasts.push(t('ar.added', { name: name.value.trim() }), 'success')
    name.value = ''
    icon.value = ''
  } catch {
    /* toasted */
  } finally {
    adding.value = false
  }
}

async function rename(a: AreaRegistryEntry, ev: Event) {
  const input = ev.target as HTMLInputElement
  const next = input.value.trim()
  if (next === a.name) return
  if (!next) {
    input.value = a.name
    return
  }
  try {
    await hass.edit({ type: 'config/area_registry/update', area_id: a.area_id, name: next })
  } catch {
    input.value = a.name
  }
}

async function setIcon(a: AreaRegistryEntry, value: string) {
  const next = value.trim()
  if (next === (a.icon ?? '')) return
  await hass.edit({ type: 'config/area_registry/update', area_id: a.area_id, icon: next || null }).catch(() => {})
}

async function remove(a: AreaRegistryEntry) {
  const n = counts.value[a.area_id] ?? 0
  const ask = t('ar.delete_q', { name: a.name })
  if (!confirm(n ? `${ask} ${t('ar.orphans', { count: n })}` : ask)) return
  await hass.edit({ type: 'config/area_registry/delete', area_id: a.area_id }).catch(() => {})
}
</script>

<template>
  <div class="areas">
    <section class="card" :aria-label="t('ar.add_h')">
      <h2>{{ t('ar.add_h') }}</h2>
      <form class="add" @submit.prevent="add">
        <label class="field grow">
          <span>{{ t('nd.name') }}</span>
          <input v-model="name" class="input" maxlength="255" :placeholder="t('ar.kitchen')" data-testid="area-name" />
        </label>
        <label class="field">
          <span>{{ t('ce.icon') }}</span>
          <IconPicker v-model="icon" />
        </label>
        <button type="submit" class="btn btn-primary" :disabled="!name.trim() || adding" data-testid="area-add"><Icon name="plus" :size="18" />{{ t('ed.add') }}</button>
      </form>
    </section>

    <section class="card">
      <h2>{{ t('settings.page.areas') }}<NewPip id="area-entities" /></h2>
      <p v-if="!sorted.length" class="hint">{{ t('ar.none') }}</p>
      <ul v-else class="list">
        <li v-for="a in sorted" :key="a.area_id" :data-area="a.area_id">
          <IconPicker compact :model-value="a.icon" :label="t('ar.icon_of', { name: a.name })" @update:model-value="setIcon(a, $event)" />
          <div class="what">
            <label class="field">
              <span class="visually-hidden">{{ t('ar.name_of', { name: a.name }) }}</span>
              <input class="input name" :value="a.name" maxlength="255" @change="rename(a, $event)" @keydown.enter="($event.target as HTMLInputElement).blur()" />
            </label>
            <RouterLink class="count" :to="{ path: '/entities', query: { area: a.area_id } }">{{ t('sc.entities', { count: shown(a.area_id) }) }}</RouterLink>
          </div>
          <button type="button" class="icon-btn" :aria-label="t('ar.delete_name', { name: a.name })" @click="remove(a)"><Icon name="trash" :size="18" /></button>
        </li>
      </ul>
      <p class="hint">{{ t('ar.where') }}</p>
    </section>
  </div>
</template>

<style scoped>
.areas {
  display: grid;
  gap: 20px;
}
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
.add {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
}
.grow {
  flex: 1;
  min-width: 180px;
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: 12px;
  padding: 10px 0;
  border-top: var(--outline);
}
.list li:first-child {
  border-top: 0;
}
.what {
  display: grid;
  gap: 0;
  min-width: 0;
}
/* The name reads as a title until it's hovered or edited. */
.what .name {
  min-height: 36px;
  background: transparent;
  border-color: transparent;
  font-weight: 650;
  padding-inline: 8px;
  margin-inline: -8px;
  width: calc(100% + 16px);
}
.what .name:hover {
  border-color: var(--control-line);
}
.what .name:focus {
  background: var(--surface-2);
  border-color: var(--accent);
}
.what .count {
  justify-self: start;
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
  text-decoration: none;
}
.what .count:hover {
  color: var(--ink);
  text-decoration: underline;
}
</style>
