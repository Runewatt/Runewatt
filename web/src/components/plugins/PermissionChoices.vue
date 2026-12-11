<script setup lang="ts">
import { computed } from 'vue'
import { t, type Key } from '@/i18n'
import { permissionGroups } from '@/plugins/permissionGroups'
import type { CapabilityRequest, Risk } from '@/plugins/types'

const props = defineProps<{ requests: CapabilityRequest[]; granted: Set<string> }>()
const emit = defineEmits<{ toggle: [key: string, optional?: boolean] }>()
const groups = computed(() => permissionGroups(props.requests))
const riskLabel: Record<Risk, Key> = { low: 'cps.r_low', medium: 'cps.r_medium', high: 'cps.r_high' }
</script>

<template>
  <div class="permission-groups">
    <p class="hint">{{ t('perm.independent') }}</p>
    <fieldset v-for="group in groups" :key="group.id" class="permission-group" :data-permission-group="group.id">
      <legend>{{ group.title }} <span v-if="group.sharedRisk && group.sharedRisk !== 'low'" class="risk" :class="group.sharedRisk">{{ t(riskLabel[group.sharedRisk]) }}</span></legend>
      <p v-if="group.sharedDescription" class="hint">{{ group.sharedDescription }}</p>
      <ul class="perms">
        <li v-for="c in group.rows" :key="c.key" class="perm" :data-risk="c.risk" :data-grant="c.key">
          <label class="perm-row">
            <input type="checkbox" class="check" :checked="granted.has(c.key)" :disabled="!c.optional" @change="emit('toggle', c.key, c.optional)" />
            <span class="perm-body">
              <span class="perm-title">
                {{ c.label === group.title ? c.description : c.label }}
                <span v-if="!group.sharedRisk && c.risk !== 'low'" class="risk" :class="c.risk">{{ t(riskLabel[c.risk]) }}</span>
                <span v-if="!c.optional" class="required">{{ t('cps.required') }}</span>
              </span>
              <span v-if="c.label !== group.title && !group.sharedDescription" class="perm-desc">{{ c.description }}</span>
            </span>
          </label>
          <details class="permission-details">
            <summary>{{ t('perm.details') }}</summary>
            <p><strong>{{ t('cps.why') }}</strong> {{ c.justification }}</p>
            <p>{{ c.info.describe(c.scope) }}</p>
            <code>{{ c.key }}</code>
            <p>{{ t(riskLabel[c.risk]) }} · {{ t(c.optional ? 'cps.optional' : 'cps.required') }}</p>
          </details>
        </li>
      </ul>
      <details v-if="group.discovered" class="discovery-details">
        <summary>{{ t('perm.discovery_h') }}</summary>
        <p>{{ t('perm.discovery_p') }}</p>
      </details>
    </fieldset>
  </div>
</template>

<style scoped>
.permission-groups { display: grid; gap: 14px; }
.hint { margin: 0; color: var(--ink-muted); font-size: var(--t-s); }
.permission-group { min-width: 0; margin: 0; padding: 8px 12px 10px; border: 1px solid var(--line); border-radius: var(--radius-m); }
legend { max-width: 100%; padding-inline: 5px; font-size: var(--t-m); font-weight: 700; overflow-wrap: anywhere; }
.perms { list-style: none; margin: 0; padding: 0; }
.perm { padding: 8px 0; }
.perm + .perm { border-top: 1px solid var(--line); }
.perm-row { display: flex; gap: 10px; cursor: pointer; }
.check { flex: none; width: 20px; height: 20px; margin-top: 2px; accent-color: var(--accent); }
.perm-body { min-width: 0; display: grid; gap: 3px; }
.perm-title { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; font-weight: 650; overflow-wrap: anywhere; }
.perm-desc { color: var(--ink-muted); font-size: var(--t-s); overflow-wrap: anywhere; }
.risk, .required { font-size: var(--t-xs); font-weight: 600; }
.risk.medium { color: var(--warn); }
.risk.high { color: var(--danger); }
.required { color: var(--ink-muted); }
.permission-details { margin: 4px 0 0 30px; }
details { font-size: var(--t-s); color: var(--ink-muted); }
summary { cursor: pointer; width: fit-content; }
details p { margin: 6px 0; }
code { overflow-wrap: anywhere; color: var(--ink); }
.discovery-details { margin-top: 8px; border-top: 1px solid var(--line); padding-top: 8px; }
</style>
