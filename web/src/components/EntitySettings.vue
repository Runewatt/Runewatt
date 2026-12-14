<script setup lang="ts">
import IconPicker from '@/components/IconPicker.vue'
import { computed, ref, watch } from 'vue'
import Icon from './Icon.vue'
import NewPip from './NewPip.vue'
import LabelPicker from './LabelPicker.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
import { canChangeId, entityPatch, findDevice, formFor, validEntityId, VOICE_SENSITIVE, type EntityForm } from '@/ha/registry'
import type { HassEntity } from '@/ha/types'

/** An entity's own settings: its name, icon, area, labels, whether dashboards and voice see it, its aliases, and (where it can) its id. */
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
const ui = useUi()
const toasts = useToasts()

const entry = computed(() => hass.registry.find((e) => e.entity_id === props.entity.entity_id))
const restored = computed(() => props.entity.attributes.restored === true)
/** The area of its device, which it's in while it has no area of its own. */
const deviceArea = computed(() => {
  const d = entry.value?.device_id ? findDevice(hass.devices, entry.value.device_id) : undefined
  return d?.area_id ? (hass.areas.find((a) => a.area_id === d.area_id)?.name ?? d.area_id) : null
})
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
    ? t('es.id_rule', { domain: domain.value })
    : '',
)
const busy = useBusy()

function save() {
  const p = patch.value
  if (!p || !entry.value || idError.value) return
  const id = entry.value.entity_id
  void busy.run('save', async () => {
    try {
      await hass.edit({ type: 'config/entity_registry/update', entity_id: id, ...p })
      if (typeof p.new_entity_id === 'string') ui.openEntity(p.new_entity_id)
      toasts.push(t('ed.saved'), 'success')
    } catch {
      /* toasted */
    }
  })
}
function reset() {
  if (entry.value) form.value = formFor(entry.value, deviceClass.value)
}

function disable() {
  const e = entry.value
  if (!e || busy.is('disable')) return
  const name = String(props.entity.attributes.friendly_name ?? e.entity_id)
  if (!confirm(t('es.disable_confirm', { name }))) return
  void busy.run('disable', async () => {
    try {
      await hass.edit({ type: 'config/entity_registry/update', entity_id: e.entity_id, disabled_by: 'user' })
      ui.closeEntity()
      toasts.push(t('es.disabled', { name }), 'success')
    } catch {
      /* toasted */
    }
  })
}

function remove() {
  const e = entry.value
  if (!e || busy.is('remove') || !confirm(t('es.remove_confirm', { id: e.entity_id }))) return
  void busy.run('remove', async () => {
    try {
      await hass.edit({ type: 'config/entity_registry/remove', entity_id: e.entity_id })
      ui.closeEntity()
    } catch {
      /* toasted */
    }
  })
}
</script>

<template>
  <section v-if="form && entry" class="block settings" :aria-label="t('nav.settings')">
    <h3>{{ t('nav.settings') }}</h3>
    <form class="grid" @submit.prevent="save">
      <label class="field">
        <span>{{ t('nd.name') }}</span>
        <input v-model="form.name" class="input" maxlength="255" :placeholder="entry.original_name ?? t('es.own_name')" data-testid="entity-name" />
      </label>
      <label class="field">
        <span>{{ t('hp.icon') }}</span>
        <IconPicker v-model="form.icon" />
      </label>
      <label class="field">
        <span>{{ t('es.area') }}</span>
        <select v-model="form.area_id" class="input" data-testid="entity-area">
          <option value="">{{ deviceArea ? t('es.area_device', { name: deviceArea }) : t('dr.no_area') }}</option>
          <option v-for="a in hass.areas" :key="a.area_id" :value="a.area_id">{{ a.name }}</option>
        </select>
      </label>
      <div class="field" role="group" :aria-label="t('lb.labels')">
        <span>{{ t('lb.labels') }}<NewPip id="floors-labels" /></span>
        <LabelPicker v-model="form.labels" />
      </div>
      <label v-if="idEditable" class="field">
        <span>{{ t('es.entity_id') }}</span>
        <input v-model="form.entity_id" class="input mono" spellcheck="false" autocomplete="off" data-testid="entity-id" />
        <small v-if="idError" class="err">{{ idError }}</small>
      </label>
      <label class="switch">
        <input v-model="form.shown" type="checkbox" role="switch" />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        <span>{{ t('es.shown') }}</span>
      </label>
      <label class="switch">
        <input v-model="form.voice" type="checkbox" role="switch" :disabled="!form.shown" data-testid="entity-voice" />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        <span>{{ t('es.voice') }}<NewPip :ids="['voice-agent', 'voice-confirm']" /></span>
      </label>
      <p v-if="sensitive && form.voice && form.shown" class="hint warn" data-testid="entity-voice-warn">
        {{ t('es.voice_warn') }}
      </p>
      <label class="field">
        <span>{{ t('es.aliases') }}</span>
        <input v-model="form.aliases" class="input" maxlength="2000" :placeholder="t('es.aliases_ph')" data-testid="entity-aliases" />
      </label>
      <p class="hint">{{ t('es.hint') }}</p>
      <div class="row">
        <button v-busy="busy.is('save')" type="submit" class="btn btn-primary btn-small" :disabled="!patch || !!idError" data-testid="entity-save">
          {{ t('gen.save') }}
        </button>
        <button v-if="patch" type="button" class="btn btn-ghost btn-small" @click="reset">{{ t('es.undo') }}</button>
        <span class="grow"></span>
        <button v-if="restored" v-busy="busy.is('remove')" type="button" class="btn btn-danger btn-small" @click="remove"><Icon name="trash" :size="16" />{{ t('ap.remove') }}</button>
        <button v-busy="busy.is('disable')" type="button" class="btn btn-danger btn-small" data-testid="entity-disable" @click="disable">{{ t('es.disable') }}</button>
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
  font-weight: var(--weight-strong);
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
