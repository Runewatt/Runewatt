<script setup lang="ts">
import { computed, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import type { AlarmMode, Card, CardAction } from '../types'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { entityName } from '@/utils/entity'
import ConfirmActionSheet from '../ConfirmActionSheet.vue'
import CardMissing from './CardMissing.vue'

// Arming and disarming are always sensitive: every press goes through the app-themed
// confirmation sheet. The keypad shows when the panel reports a code format.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const toasts = useToasts()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const modes = computed<AlarmMode[]>(() => props.card.options?.modes ?? ['home', 'away'])
const needsCode = computed(() => !!e.value?.attributes.code_format)
const code = ref('')
const pending = ref<CardAction | null>(null)
const armed = computed(() => !!e.value && e.value.state.startsWith('armed'))
const STATE: Record<string, string> = {
  disarmed: 'Disarmed', armed_home: 'Armed home', armed_away: 'Armed away', armed_night: 'Armed night', armed_vacation: 'Armed vacation',
  arming: 'Arming…', disarming: 'Disarming…', pending: 'Entry delay', triggered: 'Triggered',
}
const MODE_LABEL: Record<AlarmMode, string> = { home: 'Arm home', away: 'Arm away', night: 'Arm night', vacation: 'Arm vacation' }

function ask(service: string, label: string) {
  if (!e.value) return
  pending.value = {
    label,
    service: `alarm_control_panel.${service}`,
    target: { entity_id: [e.value.entity_id] },
    ...(needsCode.value && code.value ? { data: { code: code.value } } : {}),
    confirm: true,
  }
}
async function run(a: CardAction) {
  pending.value = null
  const [domain, service] = a.service.split('.') as [string, string]
  try {
    await hass.callService(domain, service, a.data, { entity_id: a.target.entity_id })
    toasts.push(`${a.label}: done`, 'success')
  } catch {
    /* toast shown by the store */
  } finally {
    code.value = ''
  }
}
const press = (k: string) => code.value.length < 8 && (code.value += k)
</script>

<template>
  <CardMissing v-if="!e" :entity="card.entity" />
  <div v-else class="dcard alarm" :class="[e.state, { armed }]">
    <div class="top">
      <span class="badge"><Icon :name="armed || e.state === 'triggered' ? 'shield' : 'unlock'" :size="26" /></span>
      <div>
        <span class="dcard-name">{{ card.title || entityName(e) }}</span>
        <span class="st">{{ STATE[e.state] ?? e.state }}</span>
      </div>
    </div>
    <div v-if="needsCode" class="pad">
      <output class="code" :aria-label="`Code, ${code.length} digits`">{{ code ? '•'.repeat(code.length) : 'Enter code' }}</output>
      <div class="keys">
        <button v-for="k in ['1', '2', '3', '4', '5', '6', '7', '8', '9']" :key="k" type="button" class="key" @click="press(k)">{{ k }}</button>
        <button type="button" class="key ghost" aria-label="Clear" @click="code = ''"><Icon name="close" :size="16" /></button>
        <button type="button" class="key" @click="press('0')">0</button>
        <button type="button" class="key ghost" aria-label="Delete a digit" @click="code = code.slice(0, -1)"><Icon name="undo" :size="16" /></button>
      </div>
    </div>
    <div class="acts">
      <template v-if="armed || e.state === 'triggered' || e.state === 'pending'">
        <button type="button" class="act primary" @click="ask('alarm_disarm', 'Disarm')"><Icon name="unlock" :size="16" /> Disarm</button>
      </template>
      <template v-else>
        <button v-for="m in modes" :key="m" type="button" class="act" @click="ask(`alarm_arm_${m}`, MODE_LABEL[m])"><Icon name="shield" :size="16" /> {{ MODE_LABEL[m] }}</button>
      </template>
    </div>
    <ConfirmActionSheet :action="pending" @close="pending = null" @confirm="run" />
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
  border-radius: 50%;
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
  font-weight: 700;
}
.pad {
  display: grid;
  gap: 8px;
  justify-items: center;
}
.code {
  min-height: 28px;
  font-size: var(--t-m);
  letter-spacing: 0.3em;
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
  font-weight: 700;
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
  border-radius: 99px;
  background: var(--surface-2);
  font-weight: 700;
  font-size: var(--t-s);
}
.act.primary {
  background: var(--accent);
  color: var(--accent-ink);
}
</style>
