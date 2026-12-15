<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Sheet from './Sheet.vue'
import Icon from './Icon.vue'
import DrawerHistory from './DrawerHistory.vue'
import EntityCard from './cards/EntityCard.vue'
import MediaExtras from './cards/MediaExtras.vue'
import FanExtras from './cards/FanExtras.vue'
import LightExtras from './cards/LightExtras.vue'
import CoverExtras from './cards/CoverExtras.vue'
import ValveExtras from './cards/ValveExtras.vue'
import ClimateExtras from './cards/ClimateExtras.vue'
import HumidifierExtras from './cards/HumidifierExtras.vue'
import WaterHeaterExtras from './cards/WaterHeaterExtras.vue'
import SirenExtras from './cards/SirenExtras.vue'
import VacuumExtras from './cards/VacuumExtras.vue'
import MowerExtras from './cards/MowerExtras.vue'
import UpdateExtras from './cards/UpdateExtras.vue'
import InfraredExtras from './cards/InfraredExtras.vue'
import TemporalExtras from './cards/TemporalExtras.vue'
import SceneExtras from './cards/SceneExtras.vue'
import NotifyExtras from './cards/NotifyExtras.vue'
import LockExtras from './cards/LockExtras.vue'
import AlarmPanelCard from '@/dashboards/cards/AlarmPanelCard.vue'
import CameraPlayer from './CameraPlayer.vue'
import EntitySettings from './EntitySettings.vue'
import GroupMembers from './GroupMembers.vue'
import TodoItems from './TodoItems.vue'
import EntityPages from '@/plugin-ui/EntityPages.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { useNow } from '@/composables/useNow'
import { domainOf, entityName, iconFor, relativeTime, stateLabel } from '@/utils/entity'
import { changedBy, type ActivityEntry } from '@/tokens/activity'
import { t } from '@/i18n'
import { deviceName, findDevice } from '@/ha/registry'

const hass = useHass()
const ui = useUi()
const toasts = useToasts()
const now = useNow(15_000)

const entity = computed(() => (ui.drawerEntity ? hass.entities[ui.drawerEntity] : undefined))
const area = computed(() => (entity.value ? hass.areaName(entity.value.entity_id) : undefined))
/** The device it's on, linked to that device's page (its entities, name and area). */
const device = computed(() => {
  const id = entity.value && hass.registry.find((e) => e.entity_id === entity.value!.entity_id)?.device_id
  return id ? findDevice(hass.devices, id) : undefined
})
const isMedia = computed(() => !!entity.value && domainOf(entity.value.entity_id) === 'media_player')
const numeric = computed(() => !!entity.value && entity.value.state.trim() !== '' && Number.isFinite(Number(entity.value.state)) && domainOf(entity.value.entity_id) === 'sensor')
const isFan = computed(() => !!entity.value && domainOf(entity.value.entity_id) === 'fan')
const isCamera = computed(() => !!entity.value && domainOf(entity.value.entity_id) === 'camera')

// Who made the last change, from the activity log (kept with history, so it survives restarts).
const lastChange = ref<ActivityEntry | null>(null)
watch(
  // Compared one by one: an attribute update (a power reading each second) isn't a change.
  [() => entity.value?.entity_id, () => entity.value?.last_changed] as const,
  async ([id, changed]) => {
    lastChange.value = null
    const c = hass.conn
    if (!id || !changed || !c) return
    try {
      const entries = await c.sendMessagePromise<ActivityEntry[]>({ type: 'runewatt/activity/list', entity_id: id, limit: 5 })
      const at = Date.parse(changed)
      // The entry for this change: the newest state change, within a moment of last_changed.
      const e = entries.find((x) => x.kind === 'state_changed')
      if (e && Math.abs(Date.parse(e.time) - at) < 2000 && ui.drawerEntity === id) lastChange.value = e
    } catch {
      // No history:read, or an older server: say nothing.
    }
  },
  { immediate: true },
)
const changedByText = computed(() => (lastChange.value ? changedBy(lastChange.value) : ''))

const attrs = computed(() =>
  entity.value
    ? Object.entries(entity.value.attributes)
        .filter(([k]) => k !== 'friendly_name')
        .map(([k, v]) => [k, attrText(v)] as const)
    : [],
)
/** An attribute as text: floats lose their binary noise (33.333333333333336 → 33.3333), lists of words read as a list. */
function attrText(v: unknown): string {
  if (typeof v === 'number') return Number.isInteger(v) ? String(v) : String(Number(v.toFixed(4)))
  if (Array.isArray(v) && v.every((x) => typeof x === 'string' || typeof x === 'number')) return v.join(', ')
  return typeof v === 'object' && v !== null ? JSON.stringify(v) : String(v)
}
const showCard = computed(() => entity.value && !['sensor', 'binary_sensor', 'weather', 'scene', 'camera', 'todo'].includes(domainOf(entity.value.entity_id)))

async function copyId() {
  if (!entity.value) return
  try {
    await navigator.clipboard.writeText(entity.value.entity_id)
    toasts.push(t('dr.copied'), 'success')
  } catch {
    toasts.push(t('dr.copy_failed'), 'error')
  }
}
</script>

<template>
  <Sheet :open="!!entity" labelledby="drawer-title" @close="ui.closeEntity()">
    <div v-if="entity" class="drawer">
      <div class="top">
        <span class="ic"><Icon :name="iconFor(entity)" :size="22" /></span>
        <div class="titles">
          <h2 id="drawer-title">{{ entityName(entity, area) }}</h2>
          <p class="sub">
            {{ area ?? t('dr.no_area') }}<template v-if="device && hass.mode !== 'share'">
              · <RouterLink class="devlink" :to="{ path: '/entities', query: { device: device.id } }" data-testid="drawer-device" @click="ui.closeEntity()">{{ deviceName(device) }}</RouterLink></template>
          </p>
        </div>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" @click="ui.closeEntity()"><Icon name="close" /></button>
      </div>

      <div class="state">
        <span class="big">{{ stateLabel(entity) }}</span>
        <span class="since">{{ t('dr.changed', { when: relativeTime(entity.last_changed, now) }) }}<template v-if="changedByText"> {{ changedByText }}</template></span>
      </div>

      <div v-if="isCamera" class="live">
        <CameraPlayer :key="entity.entity_id" :entity-id="entity.entity_id" live />
      </div>

      <div v-if="showCard" class="control">
        <LockExtras v-if="domainOf(entity.entity_id) === 'lock'" :key="entity.entity_id" :entity="entity" />
        <AlarmPanelCard
          v-else-if="domainOf(entity.entity_id) === 'alarm_control_panel'"
          :key="entity.entity_id"
          :card="{ id: 'drawer', type: 'alarm-panel', entity: entity.entity_id, options: { modes: ['away', 'home', 'night', 'vacation', 'custom_bypass'] } }"
        />
        <EntityCard v-else :entity="entity" :area-name="area" />
        <MediaExtras v-if="isMedia" :entity="entity" />
        <FanExtras v-else-if="isFan" :entity="entity" />
        <LightExtras v-else-if="domainOf(entity.entity_id) === 'light'" :key="entity.entity_id" :entity="entity" />
        <ValveExtras v-else-if="domainOf(entity.entity_id) === 'valve'" :key="entity.entity_id" :entity="entity" />
        <CoverExtras v-else-if="domainOf(entity.entity_id) === 'cover'" :key="entity.entity_id" :entity="entity" />
        <NotifyExtras v-else-if="domainOf(entity.entity_id) === 'notify'" :key="entity.entity_id" :entity="entity" />
        <TemporalExtras v-else-if="['date', 'time', 'datetime'].includes(domainOf(entity.entity_id))" :key="entity.entity_id" :entity="entity" />
        <InfraredExtras v-else-if="domainOf(entity.entity_id) === 'infrared'" :key="entity.entity_id" :entity="entity" />
        <UpdateExtras v-else-if="domainOf(entity.entity_id) === 'update'" :key="entity.entity_id" :entity="entity" />
        <MowerExtras v-else-if="domainOf(entity.entity_id) === 'lawn_mower'" :key="entity.entity_id" :entity="entity" />
        <VacuumExtras v-else-if="domainOf(entity.entity_id) === 'vacuum'" :key="entity.entity_id" :entity="entity" />
        <SirenExtras v-else-if="domainOf(entity.entity_id) === 'siren'" :key="entity.entity_id" :entity="entity" />
        <WaterHeaterExtras v-else-if="domainOf(entity.entity_id) === 'water_heater'" :key="entity.entity_id" :entity="entity" />
        <HumidifierExtras v-else-if="domainOf(entity.entity_id) === 'humidifier'" :key="entity.entity_id" :entity="entity" />
        <ClimateExtras v-else-if="domainOf(entity.entity_id) === 'climate'" :key="entity.entity_id" :entity="entity" />
      </div>
      <SceneExtras v-if="domainOf(entity.entity_id) === 'scene'" :key="entity.entity_id" :entity="entity" />
      <GroupMembers :entity="entity" />
      <EntityPages :entity-id="entity.entity_id" @open="ui.closeEntity()" />
      <TodoItems v-if="domainOf(entity.entity_id) === 'todo'" :key="entity.entity_id" :entity="entity" />

      <DrawerHistory :key="entity.entity_id" :entity="entity" :numeric="numeric" />

      <section class="block">
        <h3>{{ t('dr.attributes') }}</h3>
        <dl class="attrs">
          <template v-for="[k, v] in attrs" :key="k">
            <dt>{{ k }}</dt>
            <dd>{{ v }}</dd>
          </template>
        </dl>
      </section>

      <EntitySettings v-if="hass.mode !== 'share'" :entity="entity" />

      <footer class="foot">
        <button class="eid" type="button" @click="copyId" :aria-label="t('dr.copy_id', { id: entity.entity_id })">
          <code>{{ entity.entity_id }}</code>
          <span>{{ t('dr.copy') }}</span>
        </button>
      </footer>
    </div>
  </Sheet>
</template>

<style scoped>
.live {
  aspect-ratio: 16 / 9;
  border-radius: var(--radius-m);
  overflow: hidden;
  background: #000;
}
.drawer {
  padding: 18px 20px 24px;
  display: grid;
  /* One column that can shrink: a wide child (the History ranges, a setting) would
     otherwise size the column past the sheet and clip the right edge. */
  grid-template-columns: minmax(0, 1fr);
  gap: 22px;
}
.top {
  display: flex;
  align-items: center;
  gap: 12px;
}
.ic {
  display: grid;
  place-items: center;
  width: 44px;
  height: 44px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.titles {
  flex: 1;
  min-width: 0;
}
.titles h2 {
  font-size: var(--t-xl);
}
.sub {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.devlink {
  color: inherit;
  text-decoration: underline;
  text-underline-offset: 2px;
}
.state {
  display: grid;
  gap: 2px;
}
.big {
  font-family: var(--font-display);
  font-stretch: 80%;
  font-weight: var(--weight-label);
  font-size: var(--t-3xl);
  line-height: 1;
  letter-spacing: -0.02em;
}
.since {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.control :deep(.tile) {
  background: var(--surface);
}
.control :deep(.tile.span-2) {
  grid-column: auto;
}
.block h3 {
  font-size: var(--t-m);
  margin-bottom: 10px;
}
.attrs {
  display: grid;
  grid-template-columns: minmax(110px, auto) 1fr;
  gap: 8px 16px;
  margin: 0;
  font-size: var(--t-s);
}
.attrs dt {
  color: var(--ink-muted);
}
.attrs dd {
  margin: 0;
  overflow-wrap: anywhere;
  font-variant-numeric: tabular-nums;
}
.eid {
  display: flex;
  align-items: center;
  justify-content: space-between;
  width: 100%;
  gap: 10px;
  padding: 10px 14px;
  border-radius: var(--radius-s);
  background: var(--surface);
  border: 1px dashed var(--line);
  font-size: var(--t-s);
}
.eid span {
  color: var(--accent);
  font-weight: var(--weight-strong);
}
.eid code {
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
