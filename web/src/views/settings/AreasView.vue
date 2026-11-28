<script setup lang="ts">
import { computed, ref } from 'vue'
import Icon from '@/components/Icon.vue'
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
const sorted = computed(() => [...hass.areas].sort((a, b) => a.name.localeCompare(b.name)))

async function add() {
  if (!name.value.trim()) return
  adding.value = true
  try {
    await hass.edit({ type: 'config/area_registry/create', name: name.value.trim(), ...(icon.value.trim() ? { icon: icon.value.trim() } : {}) })
    toasts.push(`Added ${name.value.trim()}`, 'success')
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

async function setIcon(a: AreaRegistryEntry, ev: Event) {
  const next = (ev.target as HTMLInputElement).value.trim()
  if (next === (a.icon ?? '')) return
  await hass.edit({ type: 'config/area_registry/update', area_id: a.area_id, icon: next || null }).catch(() => {})
}

async function remove(a: AreaRegistryEntry) {
  const n = counts.value[a.area_id] ?? 0
  const what = n ? ` Its ${n} ${n === 1 ? 'entity is' : 'entities are'} left without an area.` : ''
  if (!confirm(`Delete ${a.name}?${what}`)) return
  await hass.edit({ type: 'config/area_registry/delete', area_id: a.area_id }).catch(() => {})
}
</script>

<template>
  <div class="areas">
    <section class="card" aria-label="Add an area">
      <h2>Add an area</h2>
      <form class="add" @submit.prevent="add">
        <label class="field grow">
          <span>Name</span>
          <input v-model="name" class="input" maxlength="255" placeholder="Kitchen" data-testid="area-name" />
        </label>
        <label class="field">
          <span>Icon</span>
          <input v-model="icon" class="input" maxlength="255" placeholder="mdi:stove" spellcheck="false" />
        </label>
        <button type="submit" class="btn btn-primary" :disabled="!name.trim() || adding" data-testid="area-add"><Icon name="plus" :size="18" />Add</button>
      </form>
    </section>

    <section class="card" aria-label="Areas">
      <h2>Areas</h2>
      <p v-if="!sorted.length" class="hint">No areas yet. Areas group things by room, so dashboards and automations can say “the kitchen”.</p>
      <ul v-else class="list">
        <li v-for="a in sorted" :key="a.area_id" :data-area="a.area_id">
          <label class="field grow">
            <span class="visually-hidden">Name of {{ a.name }}</span>
            <input class="input" :value="a.name" maxlength="255" @change="rename(a, $event)" @keydown.enter="($event.target as HTMLInputElement).blur()" />
          </label>
          <label class="field icon">
            <span class="visually-hidden">Icon of {{ a.name }}</span>
            <input class="input" :value="a.icon ?? ''" maxlength="255" placeholder="Icon" spellcheck="false" @change="setIcon(a, $event)" />
          </label>
          <span class="count">{{ counts[a.area_id] ?? 0 }} {{ (counts[a.area_id] ?? 0) === 1 ? 'entity' : 'entities' }}</span>
          <button type="button" class="icon-btn" :aria-label="`Delete ${a.name}`" @click="remove(a)"><Icon name="trash" :size="18" /></button>
        </li>
      </ul>
      <p class="hint">To put something in an area, open it and pick the area under Settings.</p>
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
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 8px 0;
  border-top: var(--outline);
}
.icon {
  width: 170px;
}
.count {
  min-width: 80px;
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
</style>
