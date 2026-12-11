<script setup lang="ts">
import { computed, ref } from 'vue'
import type { ThemeEntry } from './types'
import ThemeSwatch from './ThemeSwatch.vue'
import { useDashboards } from './store'
import { t } from '@/i18n'
import { officialThemeRef } from '@/plugins/identity'
const props = defineProps<{ entries: ThemeEntry[]; current?: string | null }>()
const emit = defineEmits<{ pick: [ref: string] }>()
const store = useDashboards()
const preview = ref('')
const currentRef = computed(() => officialThemeRef(props.current ?? ''))
const selected = computed(() => props.entries.find(t => t.ref === preview.value) ?? props.entries.find(t => t.ref === currentRef.value) ?? props.entries[0]!)
const image = computed(() => selected.value.theme.background?.kind === 'image' ? store.resolveAsset(selected.value.theme.background.asset) : null)
function pick(t: ThemeEntry) { preview.value = t.ref; emit('pick', t.ref) }
</script>
<template>
  <article class="family" :class="{ selected: entries.some(t => t.ref === currentRef) }">
    <button class="preview" type="button" @click="pick(selected)">
      <ThemeSwatch :theme="selected.theme" :image="image" />
      <strong>{{ selected.theme.family ?? selected.theme.name }}</strong>
      <span>{{ selected.theme.variant ?? selected.theme.name }}</span>
    </button>
    <div v-if="entries.length > 1" class="swatches" :aria-label="t('ps.palette')">
      <button v-for="t in entries" :key="t.ref" type="button" :title="t.theme.variant ?? t.theme.name" :aria-label="t.theme.variant ?? t.theme.name" :aria-pressed="currentRef === t.ref" @click="pick(t)">
        <span v-for="key in ['bg', 'ink', 'accent']" :key="key" :style="{ background: t.theme.palette[key] }" />
      </button>
    </div>
  </article>
</template>
<style scoped>
.family { border: 2px solid var(--line); border-radius: var(--radius-m); padding: 10px; display: grid; align-content: start; gap: 12px; }
.family.selected { border-color: var(--selection); }
.preview { display: grid; gap: 6px; text-align: left; width: 100%; }
.preview > span { color: var(--ink-muted); font-size: var(--t-s); }
.swatches { display: flex; gap: 8px; flex-wrap: wrap; }
.swatches button { display: flex; padding: 4px; border: 2px solid transparent; border-radius: 7px; }
.swatches button[aria-pressed=true] { border-color: var(--selection); }
.swatches span { width: 13px; height: 28px; border: 1px solid color-mix(in srgb, var(--ink) 20%, transparent); }
</style>
