<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, iconFor, isActive, stateLabel, stateWord } from '@/utils/entity'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const items = computed(() => (props.card.entities ?? []).map((id) => ({ id, e: hass.entities[id] })))
const showName = computed(() => props.card.options?.show_name !== false)
const showState = computed(() => props.card.options?.show_state !== false)
const cols = computed(() => props.card.options?.columns)
</script>

<template>
  <div class="dcard glance">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <ul :style="cols ? { gridTemplateColumns: `repeat(${cols}, minmax(0, 1fr))` } : undefined">
      <li v-for="it in items" :key="it.id">
        <button type="button" class="item" :class="{ on: it.e && isActive(it.e), off: !it.e }" @click="ui.openEntity(it.id)">
          <span class="ic"><Icon :name="it.e ? iconFor(it.e) : 'alert'" :size="22" /></span>
          <span v-if="showName" class="nm">{{ it.e ? entityName(it.e) : it.id }}</span>
          <span v-if="showState" class="st">{{ it.e ? stateLabel(it.e) : stateWord('unavailable') }}</span>
        </button>
      </li>
    </ul>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
ul {
  list-style: none;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(84px, 1fr));
  gap: 4px;
  flex: 1;
  align-content: center;
}
.item {
  display: grid;
  justify-items: center;
  gap: 4px;
  width: 100%;
  padding: 8px 4px;
  border-radius: var(--radius-s, 8px);
  text-align: center;
  transition: background-color 140ms;
}
.item:hover {
  background: var(--surface-2);
}
.ic {
  color: var(--ink-muted);
}
.on .ic {
  color: var(--state-light, var(--accent));
}
.off {
  opacity: 0.55;
}
.nm {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.st {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
