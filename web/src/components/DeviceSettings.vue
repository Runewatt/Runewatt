<script setup lang="ts">
// A device's own settings, on its entities page: the name its owner gives it and its area. Its
// entities without an area of their own are in the device's area (the server resolves area
// targets the same way), so moving the device moves them; ones with their own area stay put.
import { computed, ref, watch } from 'vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { findDevice } from '@/ha/registry'
import { useHass } from '@/stores/hass'
import { useAccounts } from '@/stores/accounts'
import { useToasts } from '@/stores/toasts'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'

const props = defineProps<{ deviceId: string }>()
const hass = useHass()
const toasts = useToasts()
const accounts = useAccounts()
/** Only an admin can change the device registry (`registry:write`); the demo plays one. */
const canEdit = computed(() => hass.mode === 'demo' || !!accounts.me?.is_admin)

const device = computed(() => findDevice(hass.devices, props.deviceId))
const form = ref({ name: '', area: '' })
const reset = () => (form.value = { name: device.value?.name_by_user ?? '', area: device.value?.area_id ?? '' })
watch(() => (device.value ? JSON.stringify([device.value.name_by_user, device.value.area_id]) : ''), reset, { immediate: true })

/** The device's own name (what its plugin calls it), shown when the owner hasn't named it. */
const ownName = computed(() => (device.value ? device.value.name || device.value.model || device.value.id : ''))
const entities = computed(() => hass.registry.filter((e) => e.device_id === device.value?.id))
const ownArea = computed(() => entities.value.filter((e) => e.area_id).length)
const follow = computed(() => entities.value.length - ownArea.value)

const patch = computed(() => {
  const d = device.value
  if (!d) return null
  const p: Record<string, string | null> = {}
  const name = form.value.name.trim() || null
  if (name !== (d.name_by_user || null)) p.name_by_user = name
  const area = form.value.area || null
  if (area !== (d.area_id || null)) p.area_id = area
  return Object.keys(p).length ? p : null
})
const saving = ref(false)

async function save() {
  const d = device.value
  const p = patch.value
  if (!d || !p || saving.value) return
  saving.value = true
  markSeen('device-settings')
  try {
    await hass.edit({ type: 'config/device_registry/update', device_id: d.id, ...p })
    toasts.push(t('ed.saved'), 'success')
  } catch {
    /* toasted */
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <section v-if="device && canEdit" class="device" data-testid="device-settings" aria-labelledby="device-settings-title">
    <h2 id="device-settings-title">{{ t('dev.title') }} <NewPip id="device-settings" /></h2>
    <form class="grid" @submit.prevent="save">
      <label class="field">
        <span>{{ t('nd.name') }}</span>
        <input v-model="form.name" class="input" maxlength="255" :placeholder="ownName" data-testid="device-name" />
      </label>
      <label class="field">
        <span>{{ t('es.area') }}</span>
        <select v-model="form.area" class="input" data-testid="device-area">
          <option value="">{{ t('dr.no_area') }}</option>
          <option v-for="a in hass.areas" :key="a.area_id" :value="a.area_id">{{ a.name }}</option>
        </select>
      </label>
      <p class="hint" data-testid="device-area-hint">
        {{ t('dev.area_hint', { count: follow }) }}<template v-if="ownArea"> {{ t('dev.own_area', { count: ownArea }) }}</template>
      </p>
      <div class="row">
        <button v-busy="saving" type="submit" class="btn btn-primary btn-small" :disabled="!patch" data-testid="device-save">
          {{ t('gen.save') }}
        </button>
        <button v-if="patch" type="button" class="btn btn-ghost btn-small" @click="reset">{{ t('es.undo') }}</button>
      </div>
    </form>
  </section>
</template>

<style scoped>
.device { margin: 16px 0; padding: 16px; border: var(--outline); border-radius: var(--radius-m); background: var(--surface); }
.device h2 { font-size: var(--t-l); display: flex; align-items: center; gap: 8px; margin-bottom: 10px; }
.grid { display: grid; gap: 12px; grid-template-columns: repeat(auto-fit, minmax(min(100%, 240px), 1fr)); align-items: end; }
.hint, .row { grid-column: 1 / -1; }
.hint { margin: 0; color: var(--ink-muted); font-size: var(--t-xs); }
.row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
</style>
