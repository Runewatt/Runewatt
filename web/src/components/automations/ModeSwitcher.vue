<script setup lang="ts">
// The house's mode (select.home_mode): automations react to it with a `mode` trigger and check
// it with a `mode` condition.
import { ref } from 'vue'
import Icon from '@/components/Icon.vue'
import type { IconName } from '@/components/icons'
import { HOME_MODES, type HomeMode } from '@/automations/types'
import { useAutomations } from '@/stores/automations'
import { t, type Key } from '@/i18n'
import { vRoving } from '@/composables/roving'

const store = useAutomations()
const ICONS: Record<HomeMode, IconName> = { home: 'home', away: 'external', night: 'moon', guests: 'sparkle', vacation: 'sun' }
const LABELS: Record<HomeMode, Key> = { home: 'ce.mode_home', away: 'ce.mode_away', night: 'ce.mode_night', guests: 'atc.guests', vacation: 'ce.mode_vacation' }

/** The mode just picked, shown as chosen until the house has it. */
const picking = ref<HomeMode | null>(null)
async function pick(m: HomeMode) {
  if (picking.value || store.mode === m) return
  picking.value = m
  try {
    await store.setMode(m)
  } finally {
    picking.value = null
  }
}
</script>

<template>
  <div v-if="store.mode" class="modes" role="radiogroup" v-roving.manual :aria-label="t('atc.home_mode')" :aria-busy="!!picking || undefined">
    <span class="label">{{ t('atc.mode') }}</span>
    <button
      v-for="m in HOME_MODES"
      :key="m"
      type="button"
      role="radio"
      class="mode"
      :aria-checked="(picking ?? store.mode) === m"
      @click="pick(m)"
    >
      <span v-if="picking === m" class="busy-spinner on mode-spin" aria-hidden="true"></span><Icon v-else :name="ICONS[m]" :size="16" />{{ t(LABELS[m]) }}
    </button>
  </div>
</template>

<style scoped>
.mode-spin {
  width: 16px;
  height: 16px;
}
.modes {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px;
  padding: 4px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: var(--outline);
}
/* Wrapped onto two rows, a pill shape looks pinched. */
@media (max-width: 560px) {
  .modes {
    display: flex;
    border-radius: var(--radius-m);
  }
}
.label {
  padding: 0 10px 0 12px;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  text-transform: uppercase;
  letter-spacing: 0.06em;
}
.mode {
  min-height: 38px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  transition: background-color 160ms, color 160ms;
}
.mode:hover {
  color: var(--ink);
}
.mode[aria-checked='true'] {
  background: var(--chosen);
  color: var(--chosen-ink);
}
</style>
