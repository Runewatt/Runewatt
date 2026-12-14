<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import CameraPlayer from '@/components/CameraPlayer.vue'
import { safePicture } from '@/camera/stream'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { domainOf, entityName, iconFor, isActive, stateLabel } from '@/utils/entity'
import { t } from '@/i18n'
import { useUi } from '@/stores/ui'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
// Picture-glance: live badges for other devices over the picture.
const badges = computed(() => (props.card.entities ?? []).slice(0, 6).map((id) => ({ id, e: hass.entities[id] })))
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
// Only same-origin paths (served by Runewatt with the user's session), blob: or data: images.
// Anything else is ignored rather than loaded (the CSP would block it anyway).
const src = computed(() => safePicture(e.value?.attributes.entity_picture))
// A camera plays here: a refreshing snapshot, or the live video with camera_view: live.
const camera = computed(() => !!props.card.entity && domainOf(props.card.entity) === 'camera' && !!e.value)
</script>

<template>
  <div class="dcard image">
    <CameraPlayer v-if="camera" class="player" :entity-id="card.entity!" :live="card.options?.camera_view === 'live'" :fit="card.options?.fit ?? 'cover'" />
    <img v-else-if="src" :src="src" :alt="card.title || (e ? entityName(e) : '')" :style="{ objectFit: card.options?.fit ?? 'cover' }" />
    <div v-else class="ph">
      <Icon name="image" :size="28" />
      <span>{{ e ? t('img.no_picture', { name: entityName(e) }) : t('cm.unavailable', { name: card.entity ?? '' }) }}</span>
    </div>
    <div class="foot">
      <span class="cap">{{ card.title || (e ? entityName(e) : card.entity) }}</span>
      <span v-if="badges.length" class="badges">
        <button
          v-for="b in badges"
          :key="b.id"
          type="button"
          class="b"
          :class="{ on: b.e && isActive(b.e) }"
          :aria-label="b.e ? `${entityName(b.e)}: ${stateLabel(b.e)}` : t('cm.unavailable', { name: b.id })"
          @click.stop="ui.openEntity(b.id)"
        >
          <Icon :name="b.e ? iconFor(b.e) : 'alert'" :size="16" />
        </button>
      </span>
    </div>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.image {
  padding: 0;
}
.player,
img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
}
.ph {
  flex: 1;
  display: grid;
  place-content: center;
  justify-items: center;
  gap: 8px;
  padding: 16px;
  text-align: center;
  color: var(--ink-muted);
  font-size: var(--t-s);
  background: repeating-linear-gradient(135deg, var(--surface-2) 0 10px, var(--surface) 10px 20px);
}
.foot {
  position: relative;
  display: flex;
  align-items: center;
  gap: 8px;
  margin: auto 12px 12px;
}
.badges {
  display: flex;
  gap: 4px;
  margin-left: auto;
  padding: 3px;
  border-radius: var(--radius-pill);
  background: var(--surface);
}
.b {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  border-radius: var(--radius-dot);
  color: var(--ink-muted);
}
.b.on {
  color: var(--state-light, var(--accent));
}
.cap {
  position: relative;
  padding: 4px 10px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  font-weight: var(--weight-strong);
  font-size: var(--t-xs);
}
</style>
