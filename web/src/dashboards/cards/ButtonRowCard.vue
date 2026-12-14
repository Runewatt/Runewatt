<script setup lang="ts">
import { ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { ICONS, type IconName } from '@/components/icons'
import type { Card, CardAction } from '../types'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import ConfirmActionSheet from '../ConfirmActionSheet.vue'
import { isSensitiveAction } from '../model'
import { t } from '@/i18n'

defineProps<{ card: Card }>()
const hass = useHass()
const toasts = useToasts()
const pending = ref<CardAction | null>(null)
const busy = ref<number | null>(null)
const iconOf = (a: CardAction): IconName => (a.icon && (a.icon in ICONS || a.icon.includes(':')) ? (a.icon as IconName) : 'sparkle')

// The server refuses to save a sensitive action without `confirm`, but don't rely on the stored
// flag alone: ask again here for anything that unlocks, opens or disarms.
const asks = (a: CardAction) => a.confirm || isSensitiveAction(a.service, a.target.entity_id)

async function run(a: CardAction, i: number) {
  if (asks(a)) {
    pending.value = a
    return
  }
  await call(a, i)
}
async function call(a: CardAction, i = -1) {
  const [domain, service] = a.service.split('.') as [string, string]
  busy.value = i
  try {
    await hass.callService(domain, service, a.data, { entity_id: a.target.entity_id })
    toasts.push(t('al.done', { action: a.label }), 'success')
  } catch {
    /* toast shown by the store */
  } finally {
    busy.value = null
  }
}
</script>

<template>
  <div class="dcard buttons">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <div class="row">
      <button v-for="(a, i) in card.actions ?? []" :key="i" class="act" :class="{ busy: busy === i }" type="button" @click="run(a, i)">
        <Icon :name="iconOf(a)" :size="18" />
        <span>{{ a.label }}</span>
        <Icon v-if="asks(a)" name="shield" :size="14" class="conf" :label="t('dt.asks_confirm')" />
      </button>
    </div>
    <ConfirmActionSheet :action="pending" @close="pending = null" @confirm="(a) => (pending = null, call(a))" />
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: auto;
}
.act {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-height: 44px;
  padding: 0 16px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--ink) 9%, var(--surface));
  color: var(--ink);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  transition: transform 160ms var(--ease-spring), background-color 160ms;
}
.act:hover {
  background: color-mix(in oklab, var(--ink) 15%, var(--surface));
}
.act:active {
  transform: scale(0.96);
}
.act.busy {
  opacity: 0.6;
}
.conf {
  color: var(--ink-muted);
}
</style>
