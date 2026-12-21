<script setup lang="ts">
// One of Runewatt's built-in illustrations (art.ts), drawn in the theme around it. Decoration:
// it's hidden from screen readers, and the card it's on says what it shows.
import { computed, h, type VNode } from 'vue'
import './art.css'
import { ART_VIEWBOX, drawArt, type ArtKind, type ArtState } from './art'
import type { Shape } from './iso'

const props = defineProps<{ kind: ArtKind; state?: ArtState }>()
const shapes = computed(() => drawArt(props.kind, props.state ?? {}))
const render = (s: Shape): VNode => h(s.el, s.a, s.c?.map(render))
const Shapes = () => shapes.value.map(render)
</script>

<template>
  <svg class="rw-art" :class="`art-${kind}`" :viewBox="ART_VIEWBOX" preserveAspectRatio="xMidYMid meet" aria-hidden="true" focusable="false">
    <Shapes />
  </svg>
</template>

