<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { AlarmMode, Card, CardAction } from '../types'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { useNow } from '@/composables/useNow'
import { HassCommandError } from '@/ha/client'
import { entityName } from '@/utils/entity'
import { t, type Key } from '@/i18n'
import ConfirmActionSheet from '../ConfirmActionSheet.vue'
import { vBusy } from '@/composables/busy'
import CardMissing from './CardMissing.vue'

// Arming and disarming are always sensitive: every press goes through the app-themed
// confirmation sheet. The keypad shows when the panel reports a code format. A panel that says
// when it moves on (`ends_at`: an exit or entry delay, or how long it stays triggered) shows a
// countdown, and one that won't arm because a sensor is open offers to arm anyway (`force`).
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
// The command on its way (its service), from the confirmation until the server answers: its button and the
// confirmation's show it, and no other command starts meanwhile.
const acting = ref<string | null>(null)
const busy = computed(() => acting.value !== null)
/** An arm refused because something is open: what the server said, and the arm to try anyway. */
const refused = ref<{ message: string; service: string; label: string } | null>(null)
const now = useNow(1000)
const disabled = computed(() => !!hass.stale || e.value?.state === 'unavailable' || e.value?.state === 'disarming')
watch([() => props.card.entity, () => props.card.options?.modes?.join(','), () => e.value?.attributes.code_format, () => e.value?.attributes.supported_features, () => e.value?.attributes.code_arm_required, () => e.value?.attributes.code_disarm_required, () => e.value?.state], () => { code.value = ''; pending.value = null; refused.value = null })
const armed = computed(() => !!e.value && e.value.state.startsWith('armed'))
const STATE: Record<string, Key> = {
  disarmed: 'al.disarmed', armed_home: 'al.armed_home', armed_away: 'al.armed_away', armed_night: 'al.armed_night', armed_vacation: 'al.armed_vacation',
  armed_custom_bypass: 'al.armed_custom_bypass',
  arming: 'al.arming', disarming: 'al.disarming', pending: 'al.pending', triggered: 'al.triggered',
}
const MODE_KEY: Record<AlarmMode, Key> = { home: 'al.arm_home', away: 'al.arm_away', night: 'al.arm_night', vacation: 'al.arm_vacation', custom_bypass: 'al.arm_custom_bypass' }
const modeLabel = (m: AlarmMode) => t(MODE_KEY[m])
const stateLabel = (s: string) => (STATE[s] ? t(STATE[s]) : s)

/** Seconds until the panel moves on by itself, while it counts down. */
const left = computed(() => {
  const at = e.value?.attributes.ends_at
  if (typeof at !== 'string' || !['arming', 'pending', 'triggered'].includes(e.value?.state ?? '')) return null
  const ms = Date.parse(at)
  return Number.isFinite(ms) ? Math.max(0, Math.ceil((ms - now.value) / 1000)) : null
})
const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
const countdown = computed(() => {
  if (left.value === null || !e.value) return ''
  const next = String(e.value.attributes.next_state ?? '')
  const time = clock(left.value)
  if (e.value.state === 'pending') return t('al.goes_off_in', { time })
  if (e.value.state === 'triggered') return next === 'disarmed' ? t('al.disarms_in', { time }) : t('al.stops_in', { time })
  return t('al.armed_in', { state: stateLabel(next), time })
})
/** The sensor that set it off, by name. */
const trippedBy = computed(() => {
  const id = e.value?.attributes.tripped_by
  if (typeof id !== 'string' || !['pending', 'triggered'].includes(e.value?.state ?? '')) return ''
  return hass.entities[id] ? entityName(hass.entities[id]!) : id
})

function ask(service: string, label: string, force = false) {
  if (!e.value || disabled.value || busy.value) return
  refused.value = null
  const data = { ...(needsCode.value && code.value ? { code: code.value } : {}), ...(force ? { force: true } : {}) }
  pending.value = {
    label,
    service: `alarm_control_panel.${service}`,
    target: { entity_id: [e.value.entity_id] },
    ...(Object.keys(data).length ? { data } : {}),
    confirm: true,
  }
}
async function run(a: CardAction) {
  if (!e.value || disabled.value || busy.value || a.target.entity_id?.[0] !== e.value.entity_id || a !== pending.value) return
  code.value = ''
  const [domain, service] = a.service.split('.') as [string, string]
  acting.value = a.data?.force ? `${service}:force` : service
  // An arm that something open stops is answered here, not in a toast.
  const arming = service.startsWith('alarm_arm_') && !a.data?.force
  try {
    const target = { entity_id: a.target.entity_id }
    await (arming ? hass.callService(domain, service, a.data, target, { quiet: true }) : hass.callService(domain, service, a.data, target))
    toasts.push(t('al.done', { action: a.label }), 'success')
  } catch (err) {
    const message = err instanceof HassCommandError ? err.message : ''
    if (arming && message.includes('force: true')) refused.value = { message: message.replace(/^\S+: /, '').replace(/ \(force: true\)/, ''), service, label: a.label }
    else if (arming && !hass.stale) toasts.push(message || t('gen.dropped'), 'error')
  } finally {
    code.value = ''
    acting.value = null
    if (pending.value === a) pending.value = null
  }
}
const press = (k: string) => !disabled.value && !busy.value && code.value.length < 1024 && (code.value += k)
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
        <span v-if="countdown" class="when" role="timer" data-testid="alarm-countdown">{{ countdown }}</span>
        <span v-if="trippedBy" class="when">{{ t('al.set_off_by', { name: trippedBy }) }}</span>
      </div>
    </div>
    <div v-if="refused" class="refused" role="alert" data-testid="alarm-refused">
      <p>{{ refused.message }}</p>
      <button type="button" class="act" :disabled="disabled" v-busy="acting === `${refused.service}:force`" @click="ask(refused.service, t('al.anyway', { action: refused.label }), true)">{{ t('al.anyway', { action: refused.label }) }}</button>
    </div>
    <div v-if="needsCode" class="pad">
      <input v-model="code" class="input code" type="password" :inputmode="textCode ? 'text' : 'numeric'" :aria-label="t('al.enter_code')" :placeholder="t('al.enter_code')" maxlength="1024" autocomplete="off" :disabled="disabled || busy" />
      <div v-if="!textCode" class="keys">
        <button v-for="k in ['1', '2', '3', '4', '5', '6', '7', '8', '9']" :key="k" type="button" class="key" @click="press(k)">{{ k }}</button>
        <button type="button" class="key ghost" :aria-label="t('al.clear')" @click="code = ''"><Icon name="close" :size="16" /></button>
        <button type="button" class="key" @click="press('0')">0</button>
        <button type="button" class="key ghost" :aria-label="t('al.delete_digit')" @click="code = code.slice(0, -1)"><Icon name="undo" :size="16" /></button>
      </div>
    </div>
    <div class="acts">
      <template v-if="armed || ['triggered', 'pending', 'arming', 'disarming', 'unknown'].includes(e.state)">
        <button type="button" class="act primary" :disabled="disabled" v-busy="acting === 'alarm_disarm'" @click="ask('alarm_disarm', t('al.disarm'))"><Icon name="unlock" :size="16" /> {{ t('al.disarm') }}</button>
      </template>
      <template v-else>
        <button v-for="m in modes" :key="m" type="button" class="act" :disabled="disabled" v-busy="acting === `alarm_arm_${m}`" @click="ask(`alarm_arm_${m}`, modeLabel(m))"><Icon name="shield" :size="16" /> {{ modeLabel(m) }}</button>
      </template>
    </div>
    <ConfirmActionSheet :action="pending" :busy="busy" @close="cancel" @confirm="run" />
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
.when {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
.refused {
  display: grid;
  gap: 8px;
  padding: 10px 12px;
  border-radius: var(--radius-m);
  background: color-mix(in oklab, var(--state-alarm, var(--danger)) 12%, var(--surface));
}
.refused p {
  margin: 0;
  font-size: var(--t-s);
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
