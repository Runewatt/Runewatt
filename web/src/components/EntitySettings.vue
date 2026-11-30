<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Icon from './Icon.vue'
import NewPip from './NewPip.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { canChangeId, entityPatch, formFor, validEntityId, VOICE_SENSITIVE, type EntityForm } from '@/ha/registry'
import type { HassEntity } from '@/ha/types'

/** An entity's own settings: its name, icon, area, whether dashboards and voice see it, its aliases, and (where it can) its id. */
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
const ui = useUi()
const toasts = useToasts()

const entry = computed(() => hass.registry.find((e) => e.entity_id === props.entity.entity_id))
const restored = computed(() => props.entity.attributes.restored === true)
const idEditable = computed(() => !!entry.value && canChangeId(entry.value, restored.value))
const domain = computed(() => props.entity.entity_id.split('.')[0]!)
const deviceClass = computed(() => {
  const c = props.entity.attributes.device_class
  return typeof c === 'string' ? c : null
})
const sensitive = computed(() => VOICE_SENSITIVE.has(domain.value) || (domain.value === 'cover' && ['garage', 'gate', 'door'].includes(deviceClass.value ?? '')))

const form = ref<EntityForm | null>(null)
watch(
  () => (entry.value ? JSON.stringify(entry.value) : ''),
  () => (form.value = entry.value ? formFor(entry.value, deviceClass.value) : null),
  { immediate: true },
)
const patch = computed(() => (entry.value && form.value ? entityPatch(entry.value, form.value, deviceClass.value) : null))
const idError = computed(() =>
  form.value && idEditable.value && !validEntityId(form.value.entity_id, domain.value)
    ? `Use ${domain.value}. followed by lowercase letters, digits and underscores.`
    : '',
)
const saving = ref(false)

async function save() {
  const p = patch.value
  if (!p || !entry.value || idError.value) return
  saving.value = true
  try {
    await hass.edit({ type: 'config/entity_registry/update', entity_id: entry.value.entity_id, ...p })
    if (typeof p.new_entity_id === 'string') ui.openEntity(p.new_entity_id)
    toasts.push('Saved', 'success')
  } catch {
    /* toasted */
  } finally {
    saving.value = false
  }
}

function reset() {
  if (entry.value) form.value = formFor(entry.value, deviceClass.value)
}

async function disable() {
  const e = entry.value
  if (!e) return
  const name = String(props.entity.attributes.friendly_name ?? e.entity_id)
  if (!confirm(`Disable ${name}? It stops showing anywhere and has no state until you turn it back on from Entities.`)) return
  try {
    await hass.edit({ type: 'config/entity_registry/update', entity_id: e.entity_id, disabled_by: 'user' })
    ui.closeEntity()
    toasts.push(`${name} is disabled`, 'success')
  } catch {
    /* toasted */
  }
}

async function remove() {
  const e = entry.value
  if (!e || !confirm(`Remove ${e.entity_id}? Nothing provides it any more, so it won't come back.`)) return
  try {
    await hass.edit({ type: 'config/entity_registry/remove', entity_id: e.entity_id })
    ui.closeEntity()
  } catch {
    /* toasted */
  }
}
</script>

<template>
  <section v-if="form && entry" class="block settings" aria-label="Settings">
    <h3>Settings</h3>
    <form class="grid" @submit.prevent="save">
      <label class="field">
        <span>Name</span>
        <input v-model="form.name" class="input" maxlength="255" :placeholder="entry.original_name ?? 'Its own name'" data-testid="entity-name" />
      </label>
      <label class="field">
        <span>Icon</span>
        <input v-model="form.icon" class="input" maxlength="255" :placeholder="entry.original_icon ?? 'mdi:lightbulb'" spellcheck="false" />
      </label>
      <label class="field">
        <span>Area</span>
        <select v-model="form.area_id" class="input" data-testid="entity-area">
          <option value="">No area</option>
          <option v-for="a in hass.areas" :key="a.area_id" :value="a.area_id">{{ a.name }}</option>
        </select>
      </label>
      <label v-if="idEditable" class="field">
        <span>Entity ID</span>
        <input v-model="form.entity_id" class="input mono" spellcheck="false" autocomplete="off" data-testid="entity-id" />
        <small v-if="idError" class="err">{{ idError }}</small>
      </label>
      <label class="switch">
        <input v-model="form.shown" type="checkbox" role="switch" />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        <span>Show on dashboards that list everything</span>
      </label>
      <label class="switch">
        <input v-model="form.voice" type="checkbox" role="switch" :disabled="!form.shown" data-testid="entity-voice" />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        <span>Voice can use it<NewPip :ids="['voice-agent', 'voice-confirm']" /></span>
      </label>
      <p v-if="sensitive && form.voice && form.shown" class="hint warn" data-testid="entity-voice-warn">
        Anyone who can talk to the home can use this, including through a door or a window. Voice asks “are you sure?” before unlocking, disarming or opening it, and leaves anything that needs a code to the app.
      </p>
      <label class="field">
        <span>Other names, for voice</span>
        <input v-model="form.aliases" class="input" maxlength="2000" placeholder="big lamp, reading light" data-testid="entity-aliases" />
      </label>
      <p class="hint">Leave the name or icon empty to use the entity's own. Clearing them brings it back.</p>
      <div class="row">
        <button type="submit" class="btn btn-primary btn-small" :disabled="!patch || !!idError || saving" data-testid="entity-save">
          {{ saving ? 'Saving…' : 'Save' }}
        </button>
        <button v-if="patch" type="button" class="btn btn-ghost btn-small" @click="reset">Undo changes</button>
        <span class="grow"></span>
        <button v-if="restored" type="button" class="btn btn-danger btn-small" @click="remove"><Icon name="trash" :size="16" />Remove</button>
        <button type="button" class="btn btn-danger btn-small" data-testid="entity-disable" @click="disable">Disable</button>
      </div>
    </form>
  </section>
</template>

<style scoped>
.settings h3 {
  font-size: var(--t-m);
  margin-bottom: 10px;
}
.grid {
  display: grid;
  gap: 12px;
}
.mono {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: var(--t-s);
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.err,
.warn {
  color: var(--danger);
  font-weight: 700;
}
.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.grow {
  flex: 1;
}
.switch {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  min-height: 40px;
  cursor: pointer;
  font-size: var(--t-s);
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
  border-radius: 99px;
  background: var(--surface-3);
  transition: background-color 160ms;
}
.thumb {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  background: var(--ink);
  transition: transform 180ms var(--ease-spring);
}
.switch:has(input:disabled) {
  opacity: 0.5;
  cursor: default;
}
.switch input:checked + .track {
  background: var(--accent);
}
.switch input:checked + .track .thumb {
  transform: translateX(18px);
  background: var(--accent-ink);
}
.switch input:focus-visible + .track {
  box-shadow: 0 0 0 3px var(--bg), 0 0 0 5.5px var(--accent);
}
</style>
