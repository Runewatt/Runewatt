<script setup lang="ts">
// A button a device offers (button, input_button): scan the media libraries, make a light
// blink so you can find it, ring the chime. The whole tile presses it, and says so for a moment.
import { computed, onBeforeUnmount, ref } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useNow } from '@/composables/useNow'
import { domainOf, entityName, iconFor, relativeTime, stateWord, UNAVAILABLE } from '@/utils/entity'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity; areaName?: string }>()
const hass = useHass()
const ui = useUi()
const now = useNow(30_000)

const name = computed(() => entityName(props.entity, props.areaName))
const off = computed(() => UNAVAILABLE.has(props.entity.state) && props.entity.state !== 'unknown')
const busy = ref(false)
const done = ref(false)
let timer: ReturnType<typeof setTimeout> | null = null

/** A button's state is when it was last pressed. */
const label = computed(() => {
  if (done.value) return t('dt.pressed')
  const at = Date.parse(props.entity.state)
  if (props.entity.state === 'unavailable') return stateWord('unavailable')
  return Number.isFinite(at) ? t('state.pressed_when', { when: relativeTime(props.entity.state, now.value) }) : t('state.never_pressed')
})

async function press() {
  if (busy.value || off.value) return
  busy.value = true
  try {
    await hass.callService(domainOf(props.entity.entity_id), 'press', undefined, { entity_id: props.entity.entity_id })
    done.value = true
    if (timer) clearTimeout(timer)
    timer = setTimeout(() => (done.value = false), 1600)
  } catch {
    // The toast says what went wrong.
  } finally {
    busy.value = false
  }
}
onBeforeUnmount(() => {
  if (timer) clearTimeout(timer)
})
</script>

<template>
  <article class="tile press" :class="{ active: done, pending: busy }">
    <button class="tile-main" type="button" :disabled="off" :aria-busy="busy || undefined" @click="press">
      <span class="tile-icon"><Icon :name="done ? 'check' : iconFor(entity)" :size="22" /></span>
      <span class="tile-text">
        <span class="tile-name">{{ name }}</span>
        <span class="tile-state" aria-live="polite">{{ label }}</span>
      </span>
      <span class="visually-hidden">, {{ t('dt.hint_press') }}</span>
    </button>
    <button class="icon-btn tile-more" type="button" :aria-label="t('dt.details', { name })" @click="ui.openEntity(entity.entity_id)">
      <Icon name="chevron" :size="18" />
    </button>
  </article>
</template>

<style scoped>
.press .tile-icon {
  transition:
    background-color 300ms,
    color 300ms,
    transform 280ms var(--ease-spring);
}
.press .tile-main:active .tile-icon {
  transform: scale(0.88);
}
.press .tile-main:disabled {
  opacity: 0.55;
}
</style>
