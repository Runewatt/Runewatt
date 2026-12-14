<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { AlarmMode, Card, CardAction } from '../types'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { entityName } from '@/utils/entity'
import { t, type Key } from '@/i18n'
import ConfirmActionSheet from '../ConfirmActionSheet.vue'
import CardMissing from './CardMissing.vue'

// Arming and disarming are always sensitive: every press goes through the app-themed
// confirmation sheet. The keypad shows when the panel reports a code format.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const toasts = useToasts()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const FEATURES: Record<AlarmMode, number> = { home: 1, away: 2, night: 4, vacation: 32, custom_bypass: 16 }
const modes = computed<AlarmMode[]>(() => (props.card.options?.modes ?? ['home', 'away'] as AlarmMode[]).filter(m =>
  (Number(e.value?.attributes.supported_features ?? 0) & FEATURES[m]) !== 0))
const needsCode = computed(() => !!e.value?.attributes.code_format)
const textCode = computed(() => e.value?.attributes.code_format === 'text')
const code = ref('')
const pending = ref<CardAction | null>(null)
const busy = ref(false)
const disabled = computed(() => busy.value || !!hass.stale || e.value?.state === 'unavailable' || e.value?.state === 'disarming')
watch(() => [props.card.entity, props.card.options?.modes?.join(','), e.value?.attributes.code_format, e.value?.attributes.supported_features, e.value?.attributes.code_arm_required, e.value?.attributes.code_disarm_required, e.value?.state], () => { code.value = ''; pending.value = null })
const armed = computed(() => !!e.value && e.value.state.startsWith('armed'))
const STATE: Record<string, Key> = {
  disarmed: 'al.disarmed', armed_home: 'al.armed_home', armed_away: 'al.armed_away', armed_night: 'al.armed_night', armed_vacation: 'al.armed_vacation',
  armed_custom_bypass: 'al.armed_custom_bypass',
  arming: 'al.arming', disarming: 'al.disarming', pending: 'al.pending', triggered: 'al.triggered',
}
const MODE_KEY: Record<AlarmMode, Key> = { home: 'al.arm_home', away: 'al.arm_away', night: 'al.arm_night', vacation: 'al.arm_vacation', custom_bypass: 'al.arm_custom_bypass' }
const modeLabel = (m: AlarmMode) => t(MODE_KEY[m])
const stateLabel = (s: string) => (STATE[s] ? t(STATE[s]) : s)

function ask(service: string, label: string) {
  if (!e.value || disabled.value) return
  pending.value = {
    label,
    service: `alarm_control_panel.${service}`,
    target: { entity_id: [e.value.entity_id] },
    ...(needsCode.value && code.value ? { data: { code: code.value } } : {}),
    confirm: true,
  }
}
async function run(a: CardAction) {
  if (!e.value || disabled.value || a.target.entity_id?.[0] !== e.value.entity_id || a !== pending.value) return
  pending.value = null
  code.value = ''
  busy.value = true
  const [domain, service] = a.service.split('.') as [string, string]
  try {
    await hass.callService(domain, service, a.data, { entity_id: a.target.entity_id })
    toasts.push(t('al.done', { action: a.label }), 'success')
  } catch {
    /* toast shown by the store */
  } finally {
    code.value = ''
    busy.value = false
  }
}
const press = (k: string) => !disabled.value && code.value.length < 1024 && (code.value += k)
function cancel() { pending.value = null; code.value = '' }
</script>

<template>
  <CardMissing v-if="!e" :entity="card.entity" />
  <div v-else class="dcard alarm" :class="[e.state, { armed }]">
    <div class="top">
      <span class="badge"><Icon :name="armed || e.state === 'triggered' ? 'shield' : 'unlock'" :size="26" /></span>
      <div>
        <span class="dcard-name">{{ card.title || entityName(e) }}</span>
        <span class="st">{{ stateLabel(e.state) }}</span>
      </div>
    </div>
    <div v-if="needsCode" class="pad">
      <input v-model="code" class="input code" type="password" :inputmode="textCode ? 'text' : 'numeric'" :aria-label="t('al.enter_code')" :placeholder="t('al.enter_code')" maxlength="1024" autocomplete="off" :disabled="disabled" />
      <div v-if="!textCode" class="keys">
        <button v-for="k in ['1', '2', '3', '4', '5', '6', '7', '8', '9']" :key="k" type="button" class="key" @click="press(k)">{{ k }}</button>
        <button type="button" class="key ghost" :aria-label="t('al.clear')" @click="code = ''"><Icon name="close" :size="16" /></button>
        <button type="button" class="key" @click="press('0')">0</button>
        <button type="button" class="key ghost" :aria-label="t('al.delete_digit')" @click="code = code.slice(0, -1)"><Icon name="undo" :size="16" /></button>
      </div>
    </div>
    <div class="acts">
      <template v-if="armed || ['triggered', 'pending', 'arming', 'disarming', 'unknown'].includes(e.state)">
        <button type="button" class="act primary" :disabled="disabled" @click="ask('alarm_disarm', t('al.disarm'))"><Icon name="unlock" :size="16" /> {{ t('al.disarm') }}</button>
      </template>
      <template v-else>
        <button v-for="m in modes" :key="m" type="button" class="act" :disabled="disabled" @click="ask(`alarm_arm_${m}`, modeLabel(m))"><Icon name="shield" :size="16" /> {{ modeLabel(m) }}</button>
      </template>
    </div>
    <ConfirmActionSheet :action="pending" @close="cancel" @confirm="run" />
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.alarm {
  gap: 14px;
}
.top {
  display: flex;
  align-items: center;
  gap: 12px;
}
.top > div {
  display: grid;
}
.badge {
  display: grid;
  place-items: center;
  width: 52px;
  height: 52px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.armed .badge {
  background: color-mix(in oklab, var(--state-locked, var(--on)) 22%, var(--surface));
  color: var(--state-locked, var(--on));
}
.triggered .badge,
.pending .badge {
  background: color-mix(in oklab, var(--state-alarm, var(--danger)) 22%, var(--surface));
  color: var(--state-alarm, var(--danger));
}
.st {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
}
.pad {
  display: grid;
  gap: 8px;
  justify-items: center;
}
.code {
  width: min(100%, 260px);
  box-sizing: border-box;
  min-height: 42px;
  text-align: center;
  font-size: var(--t-m);
  letter-spacing: 0.3em;
}
.code::placeholder {
  letter-spacing: normal;
  color: var(--ink-muted);
}
.keys {
  display: grid;
  grid-template-columns: repeat(3, 56px);
  gap: 8px;
}
.key {
  height: 44px;
  border-radius: var(--radius-s, 10px);
  background: var(--surface-2);
  font-weight: var(--weight-strong);
  font-size: var(--t-m);
  display: grid;
  place-items: center;
}
.key:active {
  transform: scale(0.95);
}
.key.ghost {
  background: transparent;
  color: var(--ink-muted);
}
.acts {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: auto;
}
.act {
  flex: 1 1 auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-height: 44px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.act.primary {
  background: var(--accent);
  color: var(--accent-ink);
}
</style>
