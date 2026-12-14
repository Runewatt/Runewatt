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
    <p v-if="requests.some(c => c.optional)" class="hint">{{ t('perm.independent') }}</p>
    <fieldset v-for="group in groups" :key="group.id" class="permission-group" :data-permission-group="group.id">
      <legend>{{ group.title }} <span v-if="group.sharedRisk === 'high'" class="risk high">{{ t(riskLabel.high) }}</span></legend>
      <ul class="perms">
        <li v-for="c in group.rows" :key="c.key" class="perm" :data-risk="c.risk" :data-grant="c.key">
          <component :is="c.optional ? 'label' : 'div'" class="perm-row" :class="{ optional: c.optional }">
            <input v-if="c.optional" type="checkbox" class="check" :checked="granted.has(c.key)" @change="emit('toggle', c.key, c.optional)" />
            <span class="perm-body">
              <span class="perm-title">
                {{ c.label === group.title ? c.description : c.label }}
                <span v-if="!group.sharedRisk && c.risk === 'high'" class="risk high">{{ t(riskLabel.high) }}</span>
                <span v-if="!c.optional" class="required">{{ t('cps.required') }}</span>
                <span v-else class="required">{{ t('cps.optional') }}</span>
              </span>
              <span class="perm-desc">{{ c.justification }}</span>
            </span>
          </component>
          <details class="permission-details" :class="{ indented: c.optional }">
            <summary>{{ t('perm.scope_details') }}</summary>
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
legend { max-width: 100%; padding-inline: 5px; font-size: var(--t-m); font-weight: var(--weight-strong); overflow-wrap: anywhere; }
.perms { list-style: none; margin: 0; padding: 0; }
.perm { padding: 8px 0; }
.perm + .perm { border-top: 1px solid var(--line); }
.perm-row { display: flex; gap: 10px; }
.perm-row.optional { cursor: pointer; }
.check { flex: none; width: 20px; height: 20px; margin-top: 2px; accent-color: var(--accent); }
.perm-body { min-width: 0; display: grid; gap: 3px; }
.perm-title { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; font-weight: calc(var(--weight-label) + 50); overflow-wrap: anywhere; }
.perm-desc { color: var(--ink-muted); font-size: var(--t-s); overflow-wrap: anywhere; }
.risk, .required { font-size: var(--t-xs); font-weight: var(--weight-label); }
.risk.medium { color: var(--warn); }
.risk.high { color: var(--danger); }
.required { color: var(--ink-muted); }
.permission-details { margin-top: 4px; }
.permission-details.indented { margin-left: 30px; }
details { font-size: var(--t-s); color: var(--ink-muted); }
summary { cursor: pointer; width: fit-content; }
details p { margin: 6px 0; }
code { overflow-wrap: anywhere; color: var(--ink); }
.discovery-details { margin-top: 8px; border-top: 1px solid var(--line); padding-top: 8px; }
</style>
