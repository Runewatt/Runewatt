<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import CameraPlayer from '@/components/CameraPlayer.vue'
import { safePicture } from '@/camera/stream'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { useDashboards } from '../store'
import { domainOf, entityName, iconFor, isActive, stateLabel } from '@/utils/entity'
import { t } from '@/i18n'
import { useUi } from '@/stores/ui'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const dashboards = useDashboards()
// Picture-glance: live badges for other devices over the picture.
const badges = computed(() => (props.card.entities ?? []).slice(0, 6).map((id) => ({ id, e: hass.entities[id] })))
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
// Artwork from an installed theme pack: only the blob: URL Runewatt made from bytes the server
// re-encoded. Never a URL from the dashboard.
const art = computed(() => props.card.options?.asset)
const artSrc = computed(() => {
  const url = art.value ? dashboards.resolveAsset(art.value) : null
  return url && url.startsWith('blob:') ? url : null
})
// Only same-origin paths (served by Runewatt with the user's session), blob: or data: images.
// Anything else is ignored rather than loaded (the CSP would block it anyway).
const src = computed(() => (art.value ? artSrc.value : safePicture(e.value?.attributes.entity_picture)))
// A camera plays here: a refreshing snapshot, or the live video with camera_view: live.
const camera = computed(() => !art.value && !!props.card.entity && domainOf(props.card.entity) === 'camera' && !!e.value)
const hero = computed(() => props.card.options?.layout === 'hero')
const subtitle = computed(() => props.card.options?.subtitle ?? '')
const caption = computed(() => props.card.title || (e.value ? entityName(e.value) : art.value ? '' : props.card.entity ?? ''))
const missing = computed(() => (art.value ? t('img.no_artwork') : e.value ? t('img.no_picture', { name: entityName(e.value) }) : t('cm.unavailable', { name: props.card.entity ?? '' })))
</script>

<template>
  <div class="dcard image" :class="{ hero }">
    <div class="frame">
      <CameraPlayer v-if="camera" class="player" :entity-id="card.entity!" :live="card.options?.camera_view === 'live'" :fit="card.options?.fit ?? 'cover'" />
      <!-- A hero's caption names the picture, so the image itself is decoration there. -->
      <img v-else-if="src" :src="src" :alt="hero && caption ? '' : caption" :style="{ objectFit: card.options?.fit ?? 'cover' }" />
      <div v-else class="ph">
        <Icon name="image" :size="28" />
        <span>{{ missing }}</span>
      </div>
    </div>
    <div v-if="caption || subtitle || badges.length" class="foot">
      <span v-if="caption || subtitle" class="cap">
        <span v-if="caption" class="ct">{{ caption }}</span>
        <span v-if="subtitle" class="cs">{{ subtitle }}</span>
      </span>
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
.frame {
  display: contents;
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
  display: grid;
  min-width: 0;
  padding: 4px 10px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  font-size: var(--t-xs);
}
.ct {
  font-weight: var(--weight-strong);
}
.cs {
  color: var(--ink-muted);
}
.ct,
.cs {
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

/* Hero: the picture framed inside the card, with its title and subtitle under it. */
.image.hero {
  padding: var(--card-pad, 14px);
  gap: 12px;
}
.hero .frame {
  position: relative;
  display: flex;
  flex: 1;
  min-height: 0;
  overflow: hidden;
  border-radius: var(--radius-s);
  background: var(--surface-2);
}
/* A hairline over the picture's edge, so light artwork still reads as framed on a light card. */
.hero .frame::after {
  content: '';
  position: absolute;
  inset: 0;
  border-radius: inherit;
  box-shadow: inset 0 0 0 1px var(--line);
  pointer-events: none;
}
.hero .foot {
  margin: 0;
  align-items: flex-end;
}
.hero .cap {
  gap: 2px;
  padding: 0;
  border-radius: 0;
  background: none;
  font-size: var(--t-s);
}
.hero .ct {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: var(--t-l);
  letter-spacing: var(--tracking, 0);
  text-transform: var(--title-transform, none);
  line-height: 1.2;
}
.hero .badges {
  background: var(--surface-2);
}
</style>
