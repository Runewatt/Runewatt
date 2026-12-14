<script setup lang="ts">
// The theme editor's faces and shapes: built-in faces or a theme pack's fonts for headings, text,
// numbers and captions (`type`, `type.faces`), and the app themes' corner shapes, pills and dots
// (`effects.corners`, `pills`, `dots`), and how gauge cards draw their value (`effects.meter`).
// Pack fonts are offered for a theme made from a pack.
import { computed } from 'vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { CORNER_SHAPES, DOT_SHAPES, METER_STYLES, PILL_SHAPES } from '@/themes/schema'
import { t as tr, type Key } from '@/i18n'
import { FONT_CHOICES } from './theme'
import { faceValue, setFace, type FaceSlot } from './packFaces'
import type { DashboardTheme } from './types'

const props = defineProps<{
  /** Which half to show: the faces (under Type) or the shapes (under Layout). */
  part: 'faces' | 'shapes'
  theme: DashboardTheme
  /** The families of the pack the theme is made from (none for other themes). */
  families: string[]
  packName?: string
}>()
const emit = defineEmits<{ update: [fn: (t: DashboardTheme) => void] }>()

const fontName = (f: string) => (f === 'system' ? tr('te.f_system') : f === 'serif' ? tr('te.f_serif') : f[0]!.toUpperCase() + f.slice(1))
/** The pack's families, plus any the theme names that the pack doesn't (so the picker shows them). */
const offered = computed(() => [...new Set([...props.families, ...Object.values(props.theme.type?.faces ?? {}).filter((f): f is string => !!f)])])
const SLOTS: { slot: FaceSlot; label: Key; none?: Key }[] = [
  { slot: 'display', label: 'te.headings' },
  { slot: 'body', label: 'cs.text' },
  { slot: 'numbers', label: 'te.numbers', none: 'te.same_headings' },
  { slot: 'mono', label: 'te.captions', none: 'te.same_text' },
]
// Numbers have no built-in face of their own: their picker shows only with pack fonts to offer.
const slots = computed(() => SLOTS.filter((s) => s.slot !== 'numbers' || offered.value.length))
function pickFace(slot: FaceSlot, value: string) {
  markSeen('theme-editor-faces')
  emit('update', (t) => setFace(t, slot, value))
}
function setEffect<K extends 'corners' | 'pills' | 'dots' | 'meter'>(k: K, v: string) {
  markSeen(k === 'meter' ? 'themeable-meters' : 'theme-editor-faces')
  emit('update', (t) => {
    const effects: Record<string, unknown> = { ...(t.effects ?? {}) }
    // Round corners and an arc are what a dashboard theme draws when left out.
    if (v === (k === 'meter' ? 'arc' : 'round')) delete effects[k]
    else effects[k] = v
    t.effects = effects as DashboardTheme['effects']
    if (!Object.keys(effects).length) delete t.effects
  })
}
</script>

<template>
  <div v-if="part === 'faces'" class="faces">
    <label v-for="s in slots" :key="s.slot" class="field">
      <span>{{ tr(s.label) }}<NewPip v-if="s.slot === 'display'" id="theme-editor-faces" /></span>
      <select class="input" :value="faceValue(theme, s.slot)" @change="(e) => pickFace(s.slot, (e.target as HTMLSelectElement).value)">
        <option v-if="s.none" value="">{{ tr(s.none) }}</option>
        <optgroup v-if="s.slot !== 'numbers'" :label="tr('te.built_in')">
          <option v-for="f in FONT_CHOICES" :key="f" :value="`b:${f}`">{{ fontName(f) }}</option>
        </optgroup>
        <optgroup v-if="offered.length" :label="packName ? tr('te.pack_fonts', { pack: packName }) : tr('te.pack_fonts_any')">
          <option v-for="f in offered" :key="f" :value="`p:${f}`">{{ f }}</option>
        </optgroup>
      </select>
    </label>
  </div>
  <div v-else class="faces">
    <label class="field"><span>{{ tr('te.corner_shape') }}<NewPip id="theme-editor-faces" /></span>
      <select class="input" :value="theme.effects?.corners ?? 'round'" @change="(e) => setEffect('corners', (e.target as HTMLSelectElement).value)">
        <option v-for="c in CORNER_SHAPES" :key="c" :value="c">{{ tr(`te.cn.${c}`) }}</option>
      </select>
    </label>
    <label class="field"><span>{{ tr('te.pill_shape') }}</span>
      <select class="input" :value="theme.effects?.pills ?? 'round'" @change="(e) => setEffect('pills', (e.target as HTMLSelectElement).value)">
        <option v-for="p in PILL_SHAPES" :key="p" :value="p">{{ tr(`te.pl.${p}`) }}</option>
      </select>
    </label>
    <label class="field"><span>{{ tr('te.dot_shape') }}</span>
      <select class="input" :value="theme.effects?.dots ?? 'round'" @change="(e) => setEffect('dots', (e.target as HTMLSelectElement).value)">
        <option v-for="d in DOT_SHAPES" :key="d" :value="d">{{ tr(`te.dt.${d}`) }}</option>
      </select>
    </label>
    <label class="field"><span>{{ tr('te.meter_style') }}<NewPip id="themeable-meters" /></span>
      <select class="input" :value="theme.effects?.meter ?? 'arc'" @change="(e) => setEffect('meter', (e.target as HTMLSelectElement).value)">
        <option v-for="m in METER_STYLES" :key="m" :value="m">{{ tr(`meter.style.${m}`) }}</option>
      </select>
    </label>
  </div>
</template>

<style scoped>
.faces {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
</style>
