<script setup lang="ts">
// The settings of anything on a plan: its ready-made styles, then every setting its kind has
// (elements.json), each as the control that suits it. A new kind or setting needs only its line in that
// file and its name in the language files.
import { computed } from 'vue'
import { t, type Key } from '@/i18n'
import type { PlanBody, PlanElement } from '../types'
import { kindOf, setStyle, setValue, valuesOf, type Group } from './elements'
import { lookOf } from './furniture'
import { LENGTHS, meters, settingsOf, shown, type Unit } from './planner'
import { sketch } from './sketch'

const props = defineProps<{ group: Group; el: PlanBody; unit: Unit }>()
const el = computed(() => props.el as PlanElement)
const kind = computed(() => kindOf(props.group, props.el.kind))
const styles = computed(() => Object.keys(kind.value.styles))
const style = computed(() => props.el.style ?? styles.value[0])
const values = computed(() => {
  const v = valuesOf(props.group, el.value)
  if (props.group !== 'furniture') return v
  // Furniture's usual size and colors come from the piece itself.
  const { size, colors } = lookOf(el.value)
  return { ...v, width: size[0], height: size[1], depth: size[2], color: colors[0], color2: colors[1], color3: colors[2] }
})
const settings = computed(() => settingsOf(props.group, props.el).filter((k) => !kind.value.params[k]!.color || values.value[k] !== undefined))
const changed = computed(() => Object.keys(kind.value.params).some((k) => k !== 'turn' && props.el[k] !== undefined))

/** What a style of this piece looks like, in the colors and size it has when it's picked. */
const picture = (s: string) => (props.group === 'furniture' ? sketch(lookOf({ kind: props.el.kind, style: s }), 'corner') : '')

const say = (prefix: string, key: string) => t(`${prefix}.${key.replace(/-/g, '_')}` as Key)
const isLength = (k: string) => LENGTHS.has(k)
const number = (k: string) => {
  const n = values.value[k]
  return typeof n !== 'number' ? '' : isLength(k) ? shown(n, props.unit) : Math.round(n * 100) / 100
}
const limit = (k: string, end: 'min' | 'max') => {
  const n = kind.value.params[k]![end]!
  return isLength(k) ? shown(n, props.unit) : n
}
function setNumber(k: string, ev: Event) {
  const p = kind.value.params[k]!
  const box = ev.target as HTMLInputElement
  const n = Number(box.value)
  if (box.value === '' || !Number.isFinite(n)) return setValue(props.group, el.value, k, undefined)
  const m = Math.min(p.max!, Math.max(p.min!, isLength(k) ? meters(n, props.unit) : n))
  setValue(props.group, el.value, k, p.whole ? Math.round(m) : m)
}
const step = (k: string, by: number) => {
  const p = kind.value.params[k]!
  setValue(props.group, el.value, k, Math.min(p.max!, Math.max(p.min!, ((values.value[k] as number) ?? p.min!) + by)))
}
</script>

<template>
  <div class="ef">
    <div v-if="styles.length > 1" class="styles" role="group" :aria-label="t('fpl.style')" data-testid="plan-styles">
      <button v-for="s in styles" :key="s" type="button" class="chip" :aria-pressed="style === s" :class="{ on: style === s, look: group === 'furniture' }" :data-testid="`style-${s}`" @click="setStyle(group, el, s)"><img v-if="picture(s)" :src="picture(s)" alt="" width="60" height="48" />{{ say('fps', s) }}</button>
    </div>
    <div class="grid">
      <template v-for="k in settings" :key="k">
        <label v-if="kind.params[k]!.of" class="field">
          <span>{{ say('fpp', k) }}</span>
          <select class="input" :value="values[k]" :data-testid="`set-${k}`" @change="setValue(group, el, k, ($event.target as HTMLSelectElement).value)">
            <option v-for="o in kind.params[k]!.of" :key="o" :value="o">{{ say('fpc', o) }}</option>
          </select>
        </label>
        <label v-else-if="kind.params[k]!.color" class="field">
          <span>{{ say('fpp', k) }}</span>
          <input class="color" type="color" :value="values[k]" :data-testid="`set-${k}`" @input="setValue(group, el, k, ($event.target as HTMLInputElement).value)" />
        </label>
        <div v-else-if="kind.params[k]!.whole && kind.params[k]!.max! <= 12" class="field">
          <span :id="`ef-${k}`">{{ say('fpp', k) }}</span>
          <div class="stepper" role="group" :aria-labelledby="`ef-${k}`">
            <button type="button" class="btn btn-small" :disabled="(values[k] as number) <= kind.params[k]!.min!" :aria-label="t('fpl.fewer', { what: say('fpp', k) })" @click="step(k, -1)">−</button>
            <output :data-testid="`set-${k}`">{{ values[k] }}</output>
            <button type="button" class="btn btn-small" :disabled="(values[k] as number) >= kind.params[k]!.max!" :aria-label="t('fpl.more', { what: say('fpp', k) })" @click="step(k, 1)">+</button>
          </div>
        </div>
        <label v-else class="field">
          <span>{{ say('fpp', k) }}{{ isLength(k) ? ` (${unit})` : k === 'turn' ? ' (°)' : '' }}</span>
          <input class="input" type="number" inputmode="decimal" :min="limit(k, 'min')" :max="limit(k, 'max')" :step="kind.params[k]!.whole ? (k === 'turn' ? 15 : 1) : 0.05" :value="number(k)" :placeholder="t('ce.automatic')" :data-testid="`set-${k}`" @change="setNumber(k, $event)" />
        </label>
      </template>
    </div>
    <button v-if="changed" type="button" class="btn btn-small btn-ghost reset" @click="setStyle(group, el, el.style ?? '')">{{ t('fpl.reset') }}</button>
  </div>
</template>

<style scoped>
.ef {
  display: grid;
  gap: 12px;
}
.styles {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.chip {
  min-height: 34px;
  padding: 0 0.85em;
  border-radius: var(--radius-pill);
  border: 1px solid var(--control-line, var(--line));
  background: var(--surface);
  color: var(--ink);
  font-size: var(--t-s);
}
.chip.on {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--accent-ink, #fff);
}
.chip.look {
  display: grid;
  justify-items: center;
  gap: 2px;
  min-width: 84px;
  padding: 6px 8px;
  border-radius: var(--radius-s);
}
.grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
  align-items: end;
}
.color {
  width: 100%;
  height: 40px;
  padding: 3px;
  border: 1px solid var(--line);
  border-radius: var(--radius-s);
  background: var(--surface);
  cursor: pointer;
}
.stepper {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}
.stepper output {
  font-variant-numeric: tabular-nums;
  font-weight: var(--weight-strong);
}
.reset {
  justify-self: start;
}
</style>
