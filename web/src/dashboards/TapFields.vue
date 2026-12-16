<script setup lang="ts">
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { domainOf, entityName } from '@/utils/entity'
import type { CardAction, TapAction } from './types'
import { TAP_TOGGLE_DOMAINS, isSensitiveService } from './model'
import { useDashboards } from './store'
import { common, t as tr } from '@/i18n'

// What a tap and a hold do, for a card that takes tap actions or for one device on a floor
// plan: anything with an entity of its own (or none) and the two actions. The parent's
// validation (validateDashboard) shows any error under the form.
type Target = { entity?: string; tap_action?: TapAction; hold_action?: TapAction }
const props = defineProps<{ target: Target }>()
const hass = useHass()
const store = useDashboards()

const canToggle = computed(() => !!props.target.entity && TAP_TOGGLE_DOMAINS.includes(domainOf(props.target.entity)))
const services = computed(() => Object.entries(hass.services).flatMap(([d, svcs]) => Object.keys(svcs).map((s) => `${d}.${s}`)).sort())
const dashboards = computed(() => store.list.map((d) => ({ id: d.dashboard_id, title: d.title })))

function kindOf(k: 'tap_action' | 'hold_action'): string {
  return props.target[k]?.action ?? 'default'
}
function setKind(k: 'tap_action' | 'hold_action', kind: string) {
  const c = props.target
  const firstEntity = c.entity ?? hass.entityList.find((e) => domainOf(e.entity_id) === 'light')?.entity_id ?? 'light.x'
  const next: Record<string, TapAction | undefined> = {
    default: undefined,
    none: { action: 'none' },
    'more-info': { action: 'more-info' },
    toggle: { action: 'toggle' },
    navigate: { action: 'navigate', dashboard: dashboards.value.find((d) => d.id !== store.current?.id)?.id ?? 'home' },
    call: { action: 'call', call: { label: tr('ce.run_label'), service: `${domainOf(firstEntity)}.toggle`, target: { entity_id: [firstEntity] } } },
  }
  if (next[kind]) c[k] = next[kind]
  else delete c[k]
}
function callOf(k: 'tap_action' | 'hold_action'): CardAction | null {
  const t = props.target[k]
  return t?.action === 'call' ? t.call : null
}
function navOf(k: 'tap_action' | 'hold_action'): { dashboard: string } | null {
  const t = props.target[k]
  return t?.action === 'navigate' ? t : null
}
function setService(a: CardAction, s: string) {
  a.service = s
  if (isSensitiveService(s)) a.confirm = true
}
function setTargets(a: CardAction, ev: Event) {
  a.target.entity_id = [...(ev.target as HTMLSelectElement).selectedOptions].map((o) => o.value).slice(0, 24)
}
</script>

<template>
  <div v-for="k in ['tap_action', 'hold_action'] as const" :key="k" class="tap">
    <label class="field">
      <span>{{ k === 'tap_action' ? tr('ce.tap') : tr('ce.hold') }}</span>
      <select :value="kindOf(k)" class="input" @change="(e) => setKind(k, (e.target as HTMLSelectElement).value)">
        <option value="default">{{ k === 'tap_action' ? tr('ce.default') : tr('ce.nothing') }}</option>
        <option value="none">{{ tr('ce.nothing') }}</option>
        <option value="more-info">{{ tr('ce.details') }}</option>
        <option v-if="canToggle" value="toggle">{{ target.entity && ['scene', 'script'].includes(domainOf(target.entity)) ? tr('sc.activate') : (common('action.toggle') ?? 'Toggle') }}</option>
        <option value="navigate">{{ tr('ce.open_dash') }}</option>
        <option value="call">{{ tr('ce.run') }}</option>
      </select>
    </label>
    <label v-if="target[k]?.action === 'navigate'" class="field">
      <span>{{ tr('ce.dashboard') }}</span>
      <select :value="navOf(k)?.dashboard" class="input" @change="(e) => (navOf(k)!.dashboard = (e.target as HTMLSelectElement).value)">
        <option v-for="d in dashboards" :key="d.id" :value="d.id">{{ d.title }}</option>
      </select>
    </label>
    <div v-if="callOf(k)" class="action">
      <input v-model="callOf(k)!.label" class="input" maxlength="40" :aria-label="tr('ce.action_name')" />
      <select :value="callOf(k)!.service" class="input" :aria-label="tr('cs.service')" @change="(e) => setService(callOf(k)!, (e.target as HTMLSelectElement).value)">
        <option v-if="!services.includes(callOf(k)!.service)" :value="callOf(k)!.service">{{ callOf(k)!.service }}</option>
        <option v-for="s in services" :key="s" :value="s">{{ s }}{{ isSensitiveService(s) ? ` ${tr('nd.asks_first')}` : '' }}</option>
      </select>
      <select multiple class="input targets" :aria-label="tr('cs.targets')" @change="(e) => setTargets(callOf(k)!, e)">
        <option
          v-for="e in hass.entityList.filter((x) => domainOf(x.entity_id) === callOf(k)!.service.split('.')[0] || callOf(k)!.service.startsWith('homeassistant.'))"
          :key="e.entity_id"
          :value="e.entity_id"
          :selected="callOf(k)!.target.entity_id.includes(e.entity_id)"
        >
          {{ entityName(e) }}
        </option>
      </select>
      <label class="check">
        <input v-model="callOf(k)!.confirm" type="checkbox" :disabled="isSensitiveService(callOf(k)!.service)" />
        {{ isSensitiveService(callOf(k)!.service) ? tr('cs.ask_required') : tr('cs.ask') }}
      </label>
    </div>
  </div>
</template>

<style scoped>
.tap {
  display: grid;
  gap: 8px;
  margin-bottom: 10px;
}
.action {
  display: grid;
  gap: 8px;
  padding: 10px;
  border-radius: var(--radius-s);
  background: var(--surface-2);
}
.targets {
  min-height: 90px;
}
.check {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 40px;
  font-size: var(--t-s);
}
</style>
