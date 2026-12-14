<script setup lang="ts">
// An event's details, from a tap in either calendar card. Everything is shown as plain text:
// titles, places and notes come from whoever wrote the event.
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import Sheet from '@/components/Sheet.vue'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import type { CalEvent } from '../../calendar/events'
import { whenText } from '../../calendar/format'
import { lengthText } from '../../calendar/comingUp'

const props = defineProps<{ event: CalEvent | null; color: string; zone: string; loc: string }>()
const emit = defineEmits<{ close: [] }>()
const hass = useHass()
const calendar = computed(() => {
  const id = props.event?.cal ?? ''
  const e = hass.entities[id]
  return e ? entityName(e) : id
})
const headingId = `ev-${Math.random().toString(36).slice(2, 9)}`
</script>

<template>
  <Sheet :open="!!event" :labelledby="headingId" width="480px" @close="emit('close')">
    <div v-if="event" class="ev" :style="{ '--cal': color }">
      <div class="top">
        <span class="cal"><span class="dot" aria-hidden="true" />{{ calendar }}</span>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" data-autofocus @click="emit('close')"><Icon name="close" /></button>
      </div>
      <h2 :id="headingId">{{ event.summary || t('cal.untitled') }}</h2>
      <p class="when">
        <Icon name="clock" :size="18" />
        <span>{{ whenText(event, zone, loc) }} <span class="len">· {{ lengthText(event) }}</span></span>
      </p>
      <p v-if="event.location" class="where"><Icon name="map" :size="18" /><span>{{ event.location }}</span></p>
      <p v-if="event.description" class="notes">{{ event.description }}</p>
    </div>
  </Sheet>
</template>

<style scoped>
.ev {
  display: grid;
  gap: 12px;
  padding: 18px 20px 22px;
}
.top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}
.cal {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.dot {
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: var(--cal);
}
h2 {
  font-size: var(--t-l, 1.35rem);
  line-height: 1.25;
  overflow-wrap: anywhere;
}
.when,
.where {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: 10px;
  align-items: start;
  color: var(--ink);
}
.when :deep(svg),
.where :deep(svg) {
  margin-top: 2px;
  color: var(--ink-muted);
}
.len {
  color: var(--ink-muted);
}
.notes {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  color: var(--ink-muted);
  max-height: 40vh;
  overflow: auto;
  border-top: 1px solid var(--line);
  padding-top: 12px;
}
</style>
