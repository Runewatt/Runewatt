<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { entityName, iconFor, isActive, stateLabel, stateWord } from '@/utils/entity'

// Live entity chips (Lovelace "badges"): icon, short name and state. Tap opens the details.
const props = defineProps<{ ids: string[] }>()
const hass = useHass()
const ui = useUi()
const items = computed(() => props.ids.map((id) => ({ id, e: hass.entities[id] })))
</script>

<template>
  <ul class="badges">
    <li v-for="it in items" :key="it.id">
      <button type="button" class="badge" :class="{ on: it.e && isActive(it.e) }" @click="ui.openEntity(it.id)">
        <Icon :name="it.e ? iconFor(it.e) : 'alert'" :size="16" />
        <span class="n">{{ it.e ? entityName(it.e) : it.id }}</span>
        <span class="s">{{ it.e ? stateLabel(it.e) : stateWord('unavailable') }}</span>
      </button>
    </li>
  </ul>
</template>

<style scoped>
.badges {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.badge {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 12px 0 10px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: var(--outline, 1px solid var(--line));
  color: var(--ink);
  font-size: var(--t-xs);
  box-shadow: var(--elev-1);
  backdrop-filter: blur(var(--card-blur, 0px));
}
.badge svg {
  color: var(--ink-muted);
}
.badge.on svg {
  color: var(--state-light, var(--accent));
}
.n {
  color: var(--ink-muted);
}
.s {
  font-weight: var(--weight-strong);
}
</style>
