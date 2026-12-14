<script setup lang="ts">
import { computed } from 'vue'
import Sheet from '@/components/Sheet.vue'
import Icon from '@/components/Icon.vue'
import type { CardAction } from './types'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { isSensitiveService } from './model'
import { slotted, t } from '@/i18n'
import { vBusy } from '@/composables/busy'

// Confirmation for a dashboard action marked `confirm` (required for unlock, disarm, open...).
// Rendered through <Sheet>, i.e. teleported out of the dashboard and pinned to the APP theme,
// so a dashboard theme can't restyle what the owner is agreeing to.
// `busy`: the confirmed call is on its way; the button shows it until the server answers.
const props = defineProps<{ action: CardAction | null; busy?: boolean }>()
const emit = defineEmits<{ close: []; confirm: [action: CardAction] }>()
const hass = useHass()
const targets = computed(() => (props.action?.target.entity_id ?? []).map((id) => (hass.entities[id] ? entityName(hass.entities[id]!) : id)))
const sensitive = computed(() => (props.action ? isSensitiveService(props.action.service) : false))
</script>

<template>
  <Sheet :open="!!action" labelledby="confirm-title" width="420px" @close="emit('close')">
    <div v-if="action" class="confirm">
      <span class="badge" :class="{ danger: sensitive }"><Icon :name="sensitive ? 'shield' : 'check'" :size="22" /></span>
      <h2 id="confirm-title">{{ action.label }}?</h2>
      <p>
        <template v-for="(p, i) in slotted(t('ca.calls'))" :key="i"
          ><code v-if="p.slot === 'service'">{{ action.service }}</code
          ><strong v-else-if="p.slot === 'targets'">{{ targets.join(', ') }}</strong
          ><template v-else>{{ p.text }}</template></template
        >
        <template v-if="sensitive"> {{ t('ca.security') }}</template>
      </p>
      <div class="actions">
        <button class="btn btn-ghost" type="button" data-autofocus @click="emit('close')">{{ t('gen.cancel') }}</button>
        <button class="btn" :class="sensitive ? 'btn-danger' : 'btn-primary'" type="button" v-busy="busy" @click="emit('confirm', action)">{{ action.label }}</button>
      </div>
    </div>
  </Sheet>
</template>

<style scoped>
.confirm {
  display: grid;
  gap: 14px;
  padding: 28px;
}
.badge {
  display: grid;
  place-items: center;
  width: 48px;
  height: 48px;
  border-radius: var(--radius-dot);
  background: var(--accent-soft);
  color: var(--accent);
}
.badge.danger {
  background: var(--danger-soft);
  color: var(--danger);
}
h2 {
  font-size: var(--t-xl);
}
p {
  color: var(--ink-muted);
  line-height: 1.5;
}
code {
  font-size: 0.92em;
  color: var(--ink);
}
.actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 6px;
}
</style>
