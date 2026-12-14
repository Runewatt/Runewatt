<script setup lang="ts">
// A gauge card's editor fields: its scale and unit, its look (a meter style, or the theme's), its
// color (the theme's accent, the device's own, or one picked) and when it warns.
import { computed } from 'vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { METER_STYLES } from '@/themes/schema'
import { t as tr } from '@/i18n'
import { ENTITY_COLOR } from './meter'
import type { CardOptions } from './types'

const props = defineProps<{ opt: CardOptions }>()

const colorMode = computed(() => (!props.opt.color ? 'theme' : props.opt.color === ENTITY_COLOR ? 'entity' : 'pick'))
function setColorMode(mode: string) {
  markSeen('themeable-meters')
  if (mode === 'theme') delete props.opt.color
  else if (mode === 'entity') props.opt.color = ENTITY_COLOR
  else props.opt.color = props.opt.color && props.opt.color !== ENTITY_COLOR ? props.opt.color : '#37f0ec'
}
function set(k: 'style' | 'severity', v: string) {
  markSeen('themeable-meters')
  if (v) props.opt[k] = v as never
  else delete props.opt[k]
}
/** A level field: a number, or left blank for the automatic level. */
function setLevel(k: 'warn' | 'danger', v: string) {
  const n = Number(v)
  if (v.trim() === '' || !Number.isFinite(n)) delete props.opt[k]
  else props.opt[k] = n
}
</script>

<template>
  <div class="row3">
    <label class="field"><span>{{ tr('cs.min') }}</span><input v-model.number="opt.min" class="input" type="number" /></label>
    <label class="field"><span>{{ tr('cs.max') }}</span><input v-model.number="opt.max" class="input" type="number" /></label>
    <label class="field"><span>{{ tr('cs.unit') }}</span><input v-model="opt.unit" class="input" maxlength="8" /></label>
  </div>
  <div class="row2">
    <label class="field">
      <span>{{ tr('cs.meter_style') }}<NewPip id="themeable-meters" /></span>
      <select class="input" :value="opt.style ?? ''" @change="(e) => set('style', (e.target as HTMLSelectElement).value)">
        <option value="">{{ tr('cs.meter_theme') }}</option>
        <option v-for="m in METER_STYLES" :key="m" :value="m">{{ tr(`meter.style.${m}`) }}</option>
      </select>
    </label>
    <label class="field">
      <span>{{ tr('cs.meter_color') }}</span>
      <span class="cpair">
        <select class="input" :value="colorMode" @change="(e) => setColorMode((e.target as HTMLSelectElement).value)">
          <option value="theme">{{ tr('cs.color_theme') }}</option>
          <option value="entity">{{ tr('cs.color_entity') }}</option>
          <option value="pick">{{ tr('cs.color_pick') }}</option>
        </select>
        <input v-if="colorMode === 'pick'" v-model="opt.color" type="color" :aria-label="tr('cs.pick_color')" />
      </span>
    </label>
  </div>
  <div class="row3">
    <label class="field">
      <span>{{ tr('cs.severity') }}</span>
      <select class="input" :value="opt.severity ?? ''" @change="(e) => set('severity', (e.target as HTMLSelectElement).value)">
        <option value="">{{ tr('cs.severity_auto') }}</option>
        <option value="low">{{ tr('cs.severity_low') }}</option>
        <option value="high">{{ tr('cs.severity_high') }}</option>
        <option value="none">{{ tr('cs.severity_none') }}</option>
      </select>
    </label>
    <template v-if="opt.severity !== 'none'">
      <label class="field">
        <span>{{ tr('cs.warn_at') }}</span>
        <input class="input" type="number" :value="opt.warn ?? ''" :placeholder="tr('cs.level_auto')" @input="(e) => setLevel('warn', (e.target as HTMLInputElement).value)" />
      </label>
      <label class="field">
        <span>{{ tr('cs.danger_at') }}</span>
        <input class="input" type="number" :value="opt.danger ?? ''" :placeholder="tr('cs.level_auto')" @input="(e) => setLevel('danger', (e.target as HTMLInputElement).value)" />
      </label>
    </template>
  </div>
</template>

<style scoped>
.row2,
.row3 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.row3 {
  grid-template-columns: 1fr 1fr 1fr;
}
.cpair {
  display: flex;
  align-items: center;
  gap: 8px;
}
.cpair select {
  flex: 1;
  min-width: 0;
}
.cpair input[type='color'] {
  flex: none;
  width: 48px;
  height: 36px;
  border: 1px solid var(--line);
  border-radius: 8px;
  background: none;
}
@media (max-width: 480px) {
  .row2,
  .row3 {
    grid-template-columns: 1fr;
  }
}
</style>
