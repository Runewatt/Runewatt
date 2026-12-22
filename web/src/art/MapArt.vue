<script setup lang="ts">
// One drawing on the network map, from either set (art.ts, network.ts). Decoration: the button
// it's in says what the device is.
import { computed, h, type VNode } from 'vue'
import './art.css'
import { ART_VIEWBOX, type ArtState } from './art'
import { drawMapArt, type MapArtKind } from './network'
import type { Shape } from './iso'

const props = defineProps<{ kind: MapArtKind; state?: ArtState }>()
const shapes = computed(() => drawMapArt(props.kind, props.state ?? {}))
const render = (s: Shape): VNode => h(s.el, s.a, s.c?.map(render))
const Shapes = () => shapes.value.map(render)
</script>

<template>
  <svg class="rw-art" :class="`art-${kind}`" :viewBox="ART_VIEWBOX" preserveAspectRatio="xMidYMid meet" aria-hidden="true" focusable="false">
    <Shapes />
  </svg>
</template>
