<script setup lang="ts">
import { computed } from 'vue'
import type { DashboardTheme } from './types'

// A tiny drawing of a theme: background, two cards, accent and a lit bulb.
const props = defineProps<{ theme: DashboardTheme | null; image?: string | null }>()
const p = computed(() => props.theme?.palette)
const bg = computed(() => {
  const b = props.theme?.background
  if (b?.kind === 'gradient') return `linear-gradient(${b.angle}deg, ${b.stops.map((s) => `${s.color} ${s.at}%`).join(', ')})`
  if (b?.kind === 'solid') return b.color
  return p.value?.bg ?? 'var(--bg)'
})
</script>

<template>
  <span class="sw" :style="{ background: bg }" aria-hidden="true">
    <img v-if="image" :src="image" alt="" class="img" />
    <span class="c1" :style="{ background: theme?.cards?.default?.surface ?? p?.surface ?? 'var(--surface)', borderRadius: `${Math.min(10, (theme?.radius?.m ?? 12) / 2)}px` }">
      <i :style="{ background: theme?.states?.light ?? p?.glow ?? 'var(--glow)' }"></i>
      <b :style="{ background: p?.ink ?? 'var(--ink)' }"></b>
    </span>
    <span class="c2" :style="{ background: theme?.cards?.['value-text']?.surface ?? p?.accent ?? 'var(--accent)', borderRadius: `${Math.min(10, (theme?.radius?.m ?? 12) / 2)}px` }"></span>
  </span>
</template>

<style scoped>
.sw {
  position: relative;
  display: block;
  width: 100%;
  aspect-ratio: 16 / 10;
  border-radius: 10px;
  overflow: hidden;
  box-shadow: inset 0 0 0 1px color-mix(in oklab, var(--ink) 12%, transparent);
}
.img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: cover;
  opacity: 0.6;
}
.c1,
.c2 {
  position: absolute;
  top: 26%;
  height: 50%;
}
.c1 {
  left: 10%;
  width: 46%;
  display: grid;
  align-content: space-between;
  padding: 7%;
  box-sizing: border-box;
}
.c1 i {
  width: 22%;
  aspect-ratio: 1;
  border-radius: var(--radius-dot);
}
.c1 b {
  width: 70%;
  height: 4px;
  border-radius: 2px;
}
.c2 {
  left: 60%;
  width: 30%;
}
</style>
