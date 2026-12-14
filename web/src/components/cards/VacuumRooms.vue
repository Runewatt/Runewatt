<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
// One request at a time: the pressed button shows it's working; the other waits.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)
const selected = ref<string[]>([]), draft = ref<Record<string, string>>({})
const options = computed(() => hass.registry.find(e => e.entity_id === props.entity.entity_id)?.options?.vacuum)
const segments = computed(() => {
  const map = props.entity.attributes.segments
  if (!map || typeof map !== 'object' || Array.isArray(map)) return []
  return Object.entries(map).filter((pair): pair is [string, string] => typeof pair[1] === 'string').sort(([a], [b]) => a.localeCompare(b))
})
const snapshot = computed(() => segments.value.map(([id, name]) => ({ id, name })))
const savedMap = computed(() => {
  const value = options.value?.area_mapping
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {}
})
const reviewed = computed(() => {
  const old = options.value?.last_seen_segments
  return Array.isArray(old) && old.length === segments.value.length && segments.value.length > 0
    && segments.value.every(([id, name]) => old.some(s => s?.id === id && s?.name === name))
    && Object.keys(savedMap.value).every(id => hass.areas.some(a => a.area_id === id))
})
const rooms = computed(() => hass.areas.filter(a => Array.isArray(savedMap.value[a.area_id]) && (savedMap.value[a.area_id] as unknown[]).length))
const disabled = computed(() => !!hass.stale || ['unknown', 'unavailable'].includes(props.entity.state) || !segments.value.length)
watch([() => props.entity.entity_id, () => JSON.stringify(snapshot.value), () => JSON.stringify(options.value),
  () => hass.areas.map(a => a.area_id).join('\0')], () => {
  selected.value = []
  const old = options.value?.last_seen_segments
  draft.value = Object.fromEntries(segments.value.map(([id, name]) => [id,
    Array.isArray(old) && old.some(s => s?.id === id && s?.name === name)
      ? Object.entries(savedMap.value).find(([area, ids]) => hass.areas.some(a => a.area_id === area) && Array.isArray(ids) && ids.includes(id))?.[0] ?? '' : '',
  ]))
}, { immediate: true })
function save() {
  if (disabled.value || busy.any.value) return
  const area_mapping: Record<string, string[]> = {}
  for (const [segment, area] of Object.entries(draft.value)) {
    if (area) (area_mapping[area] ??= []).push(segment)
  }
  const id = props.entity.entity_id, last_seen_segments = snapshot.value
  void busy.run('save', async () => {
    try { await hass.edit({ type: 'config/entity_registry/update', entity_id: id,
      options_domain: 'vacuum', options: { area_mapping, last_seen_segments } }) }
    catch { /* The store displays the error. */ }
  })
}
function clean() {
  if (disabled.value || busy.any.value || !reviewed.value || !selected.value.length) return
  const rooms = [...selected.value], id = props.entity.entity_id
  void busy.run('clean', async () => {
    try { await hass.callService('vacuum', 'clean_area', { cleaning_area_id: rooms }, { entity_id: id }) }
    catch { /* Do not retry movement commands after an uncertain reply. */ }
    finally { selected.value = [] }
  })
}
</script>

<template>
  <fieldset class="vacuum-rooms" :disabled="disabled">
    <legend>{{ t('vacuum.rooms') }}</legend>
    <p v-if="!segments.length" class="muted">{{ t('vacuum.waiting_rooms') }}</p>
    <template v-else>
      <p v-if="!reviewed" class="muted">{{ t('vacuum.review_rooms') }}</p>
      <div v-if="reviewed" class="choices">
        <label v-for="room in rooms" :key="room.area_id" class="choice">
          <input v-model="selected" type="checkbox" :value="room.area_id" />{{ room.name }}
        </label>
        <button v-busy="busy.is('clean')" class="btn" type="button" data-clean-rooms :disabled="!selected.length || other('clean')" @click="clean">{{ t('vacuum.clean_rooms') }}</button>
      </div>
      <details :open="!reviewed">
        <summary>{{ t('vacuum.assign_rooms') }}</summary>
        <form @submit.prevent="save">
          <p v-if="!hass.areas.length">{{ t('vacuum.create_rooms') }}</p>
          <label v-for="[id, name] in segments" :key="id" class="assignment">{{ name }}
            <select v-model="draft[id]" :data-segment="id">
              <option value="">{{ t('vacuum.unassigned') }}</option>
              <option v-for="room in hass.areas" :key="room.area_id" :value="room.area_id">{{ room.name }}</option>
            </select>
          </label>
          <button v-busy="busy.is('save')" class="btn" type="submit" :disabled="other('save')">{{ t('vacuum.save_rooms') }}</button>
        </form>
      </details>
    </template>
  </fieldset>
</template>

<style scoped>
.vacuum-rooms { min-width: 0; border: 0; padding: 0; margin: 12px 0 0; display: grid; gap: 12px; }
legend { margin-bottom: 8px; font-weight: var(--weight-label); }
form, .choices, .assignment { display: grid; min-width: 0; gap: 8px; }
form { margin-top: 12px; }
.choice { display: flex; align-items: center; gap: 8px; overflow-wrap: anywhere; }
select { width: 100%; min-width: 0; max-width: 100%; box-sizing: border-box; }
button { justify-self: start; }
p { margin: 0; }
</style>
