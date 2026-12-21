<script setup lang="ts">
// A device with its picture: Runewatt's drawing of it (art.ts) on a stage, what it's doing in
// big type, its battery or what's playing under that, and the few everyday controls for its
// kind (art/device.ts). A tap on the picture or the name opens its details, where everything
// else is. The drawing follows the theme and shows the state: a lamp glows, a vacuum's light
// comes on while it cleans. A card can show its own picture of the device instead (`asset`,
// from the picture library), filling the stage (`fit: cover`) or whole within it.
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import DeviceArt from '@/art/DeviceArt.vue'
import { artFor, isArtKind } from '@/art/art'
import { artState, batteryOf, deviceActions, deviceDetail, type DeviceAction } from '@/art/device'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { useDashboards } from '../store'
import { useUi } from '@/stores/ui'
import { useBusy, vBusy } from '@/composables/busy'
import { entityName, iconFor, stateLabel } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const busy = useBusy()
const dashboards = useDashboards()

// Only the blob: URL Runewatt made from the bytes the server re-encoded; never a URL from the dashboard.
const photo = computed(() => {
  const a = props.card.options?.asset
  const url = a ? dashboards.resolveAsset(a) : null
  return url && url.startsWith('blob:') ? url : null
})

const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const kind = computed(() => {
  const own = props.card.options?.art
  return isArtKind(own) ? own : artFor(e.value)
})
const name = computed(() => props.card.title || (e.value ? entityName(e.value) : (props.card.entity ?? '')))
const battery = computed(() => (e.value ? batteryOf(e.value, hass.entities) : null))
const look = computed(() => artState(e.value, battery.value))
const actions = computed(() => deviceActions(e.value))
const detail = computed(() => deviceDetail(e.value))
const disabled = computed(() => !e.value || e.value.state === 'unavailable' || !!hass.stale)

function run(a: DeviceAction) {
  const id = props.card.entity
  if (!id || disabled.value || busy.any.value) return
  void busy.run(a.service, async () => {
    try {
      await hass.callService(a.domain, a.service, {}, { entity_id: id })
    } catch {
      /* The store says what went wrong. */
    }
  })
}
const open = () => props.card.entity && ui.openEntity(props.card.entity)
</script>

<template>
  <div class="dcard device" :class="{ off: !look.on }">
    <div class="body">
    <button type="button" class="stage-btn" :aria-label="t('devc.open', { name })" @click="open">
      <span class="dcard-stage stage" :class="{ photo, cover: photo && card.options?.fit === 'cover' }">
        <img v-if="photo" class="own" :src="photo" alt="" draggable="false" />
        <DeviceArt v-else-if="kind" :kind="kind" :state="look" />
        <Icon v-else-if="e" :name="iconFor(e)" :size="40" />
      </span>
    </button>
    <div class="info">
      <span class="dcard-title">{{ name }}</span>
      <span class="dcard-figure state">{{ e ? stateLabel(e) : t('fp.missing') }}</span>
      <span v-if="detail || battery !== null" class="dcard-meta">
        <span v-if="detail" class="detail">{{ detail }}</span>
        <span v-if="battery !== null" class="battery"><Icon name="battery" :size="14" /> {{ battery }}%</span>
      </span>
      <span class="grow"></span>
      <div v-if="actions.length" class="dcard-actions" role="group" :aria-label="t('devc.controls', { name })">
        <button
          v-for="a in actions"
          :key="a.service"
          v-busy="busy.is(a.service)"
          type="button"
          class="dcard-act"
          :class="{ primary: a.primary }"
          :disabled="disabled || (busy.any.value && !busy.is(a.service))"
          :aria-label="a.icon ? t(a.label) : undefined"
          @click="run(a)"
        >
          <Icon v-if="a.icon" :name="a.icon" :size="16" :filled="a.icon !== 'power'" />
          <span v-else>{{ t(a.label) }}</span>
        </button>
      </div>
    </div>
    </div>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.device {
  container-type: inline-size;
}
.body {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 12px;
}
.stage-btn {
  flex: 0 0 44%;
  display: flex;
  min-width: 0;
  padding: 0;
  border: 0;
  background: none;
  color: inherit;
  cursor: pointer;
  border-radius: calc(var(--radius-m) - 4px);
}
.stage-btn:focus-visible {
  outline: 2px solid var(--focus, var(--accent));
  outline-offset: 2px;
}
.stage {
  flex: 1;
  padding: 8px;
  color: var(--ink-muted);
}
.stage :deep(.rw-art) {
  max-height: 140px;
}
/* The device's own picture: whole within the stage, or filling it edge to edge. An "off" device's
   picture dims a little, as the drawing does. */
.own {
  display: block;
  width: 100%;
  height: 100%;
  max-height: 160px;
  object-fit: contain;
  user-select: none;
  transition: filter 0.3s, opacity 0.3s;
}
.stage.cover {
  padding: 0;
}
.stage.cover .own {
  position: absolute;
  inset: 0;
  max-height: none;
  object-fit: cover;
}
.off .own {
  filter: saturate(0.7);
  opacity: 0.85;
}
.info {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.state {
  font-size: var(--t-m);
}
.dcard-meta {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 10px;
  align-items: center;
}
.detail {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 100%;
}
.battery {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  font-variant-numeric: tabular-nums;
}
.grow {
  flex: 1;
}
/* A narrow card stacks the picture over the words. */
@container (max-width: 280px) {
  .body {
    flex-direction: column;
    gap: 8px;
  }
  .stage-btn {
    flex: 1 1 64px;
    min-height: 64px;
  }
  .dcard-act {
    padding: 0 6px;
  }
}
</style>
