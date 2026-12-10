<script setup lang="ts">
// The rest of a media player, under its card in the details sheet: power, stop, shuffle,
// repeat, and the source and sound mode to pick from. Each shows only when the player says it
// can (supported_features), so a speaker that can't shuffle never offers it. The volume gets
// a full-width slider here, since the card beside it is often too narrow for one.
import { computed, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import Icon from '../Icon.vue'
import NewPip from '../NewPip.vue'
import { useHass } from '@/stores/hass'
import { mediaCan, MEDIA } from '@/utils/media'
import { t } from '@/i18n'

const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()

const a = computed(() => props.entity.attributes)
const can = (bit: number) => mediaCan(props.entity, bit)
const off = computed(() => ['off', 'standby'].includes(props.entity.state))
const active = computed(() => ['playing', 'paused', 'buffering'].includes(props.entity.state))
const list = (v: unknown) => (Array.isArray(v) ? v.map(String).filter((s) => s !== '') : [])
const sources = computed(() => (off.value || !can(MEDIA.SELECT_SOURCE) ? [] : list(a.value.source_list)))
const soundModes = computed(() => (off.value || !can(MEDIA.SELECT_SOUND_MODE) ? [] : list(a.value.sound_mode_list)))
/** Few enough to show as chips; more (a Roku's apps) go in a menu. */
const CHIPS = 10

const power = computed(() => (off.value ? can(MEDIA.TURN_ON) : can(MEDIA.TURN_OFF)))
const stop = computed(() => active.value && can(MEDIA.STOP))
const shuffle = computed(() => active.value && can(MEDIA.SHUFFLE_SET))
const repeat = computed(() => active.value && can(MEDIA.REPEAT_SET))
const repeatMode = computed(() => String(a.value.repeat ?? 'off'))
const NEXT_REPEAT: Record<string, string> = { off: 'all', all: 'one', one: 'off' }
const volume = computed(() => !off.value && can(MEDIA.VOLUME_SET))
const muted = computed(() => a.value.is_volume_muted === true)
const vol = ref(Math.round(Number(a.value.volume_level ?? 0) * 100))
let dragging: ReturnType<typeof setTimeout> | null = null
watch(
  () => a.value.volume_level,
  (v) => {
    if (!dragging) vol.value = Math.round(Number(v ?? 0) * 100)
  },
)
function onVol(e: Event) {
  vol.value = Number((e.target as HTMLInputElement).value)
  if (dragging) clearTimeout(dragging)
  dragging = setTimeout(() => {
    dragging = null
    hass.callService('media_player', 'volume_set', { volume_level: vol.value / 100 }, target(), { quiet: true }).catch(() => {})
  }, 200)
}
function toggleMute() {
  const next = !muted.value
  void call('volume_mute', { is_volume_muted: next }, optimistic(props.entity.state, { is_volume_muted: next }))
}
const any = computed(() => volume.value || power.value || stop.value || shuffle.value || repeat.value || sources.value.length > 0 || soundModes.value.length > 0)

const target = () => ({ entity_id: props.entity.entity_id })
const optimistic = (state: string, attributes?: Record<string, unknown>) => ({
  optimistic: { entity_id: props.entity.entity_id, state, attributes: { ...a.value, ...attributes } },
})
const call = (svc: string, data?: Record<string, unknown>, opts?: ReturnType<typeof optimistic>) =>
  hass.callService('media_player', svc, data, target(), opts).catch(() => {})

function togglePower() {
  if (off.value) void call('turn_on', undefined, optimistic('on'))
  else void call('turn_off', undefined, optimistic('off'))
}
function toggleShuffle() {
  const next = !a.value.shuffle
  void call('shuffle_set', { shuffle: next }, optimistic(props.entity.state, { shuffle: next }))
}
function cycleRepeat() {
  const next = NEXT_REPEAT[repeatMode.value] ?? 'off'
  void call('repeat_set', { repeat: next }, optimistic(props.entity.state, { repeat: next }))
}
function pick(kind: 'source' | 'sound_mode', value: string) {
  const svc = kind === 'source' ? 'select_source' : 'select_sound_mode'
  void call(svc, { [kind]: value }, optimistic(props.entity.state, { [kind]: value }))
}
</script>

<template>
  <div v-if="any" class="mx">
    <div v-if="volume" class="group">
      <h4 id="mx-volume">{{ t('cs.volume') }}<NewPip id="media-controls" /></h4>
      <div class="vol">
        <button v-if="can(MEDIA.VOLUME_MUTE)" class="icon-btn" type="button" :aria-pressed="muted" :aria-label="muted ? t('dt.unmute') : t('dt.mute')" @click="toggleMute">
          <Icon :name="muted ? 'mdi:volume-off' : 'volume'" :size="20" />
        </button>
        <input class="range" type="range" min="0" max="100" :value="vol" :style="{ '--pct': `${vol}%`, '--fill': muted ? 'var(--ink-muted)' : 'var(--ink)' }" aria-labelledby="mx-volume" @input="onVol" />
        <output class="pct" for="mx-volume">{{ vol }}%</output>
      </div>
    </div>
    <div v-if="power || stop || shuffle || repeat" class="row">
      <button v-if="power" class="chip" type="button" :data-on="!off || undefined" @click="togglePower">
        <Icon name="power" :size="16" />{{ off ? t('dt.turn_on') : t('dt.turn_off') }}
      </button>
      <button v-if="stop" class="chip" type="button" @click="call('media_stop', undefined, optimistic('idle'))">
        <Icon name="stop" :size="16" />{{ t('dt.stop') }}
      </button>
      <button v-if="shuffle" class="chip" type="button" :aria-pressed="!!a.shuffle" @click="toggleShuffle">
        <Icon name="mdi:shuffle-variant" :size="16" />{{ t('dt.shuffle') }}
      </button>
      <button v-if="repeat" class="chip" type="button" :aria-pressed="repeatMode !== 'off'" @click="cycleRepeat">
        <Icon :name="repeatMode === 'one' ? 'mdi:repeat-once' : 'mdi:repeat'" :size="16" />{{ t(`dt.repeat_${repeatMode === 'one' ? 'one' : repeatMode === 'all' ? 'all' : 'off'}`) }}
      </button>
    </div>
    <template v-for="g in [{ kind: 'source' as const, label: t('dt.source'), items: sources, value: String(a.source ?? '') }, { kind: 'sound_mode' as const, label: t('dt.sound_mode'), items: soundModes, value: String(a.sound_mode ?? '') }]" :key="g.kind">
      <div v-if="g.items.length" class="group">
        <h4 :id="`mx-${g.kind}`">{{ g.label }}</h4>
        <div v-if="g.items.length <= CHIPS" class="row" role="radiogroup" v-roving.manual :aria-labelledby="`mx-${g.kind}`">
          <button v-for="s in g.items" :key="s" class="chip" type="button" role="radio" :aria-checked="s === g.value" @click="pick(g.kind, s)">{{ s }}</button>
        </div>
        <select v-else class="select" :aria-labelledby="`mx-${g.kind}`" :value="g.value" @change="pick(g.kind, ($event.target as HTMLSelectElement).value)">
          <option v-if="!g.items.includes(g.value)" value="" disabled>—</option>
          <option v-for="s in g.items" :key="s" :value="s">{{ s }}</option>
        </select>
      </div>
    </template>
  </div>
</template>

<style scoped>
.mx {
  display: flex;
  flex-direction: column;
  gap: 14px;
  margin-top: 12px;
}
.row {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.group h4 {
  margin: 0 0 6px;
  font-size: var(--t-xs);
  font-weight: 700;
  color: var(--ink-muted);
  text-transform: uppercase;
  letter-spacing: 0.06em;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 36px;
  padding: 0 13px;
  border-radius: 99px;
  font-size: var(--t-s);
  font-weight: 650;
  color: var(--ink);
  background: var(--surface-2);
  transition: background-color 200ms, color 200ms, transform 160ms var(--ease-spring);
}
.chip:active {
  transform: scale(0.95);
}
.chip[aria-pressed='true'],
.chip[aria-checked='true'] {
  background: var(--ink);
  color: var(--bg);
}
.chip[data-on] :deep(svg) {
  color: var(--accent);
}
.vol {
  display: flex;
  align-items: center;
  gap: 8px;
}
.vol .range {
  flex: 1;
  min-width: 0;
}
.vol .icon-btn[aria-pressed='true'] {
  color: var(--accent);
}
.pct {
  min-width: 4ch;
  text-align: right;
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
  color: var(--ink-muted);
}
.select {
  width: 100%;
  min-height: 40px;
}
</style>
