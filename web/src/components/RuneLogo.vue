<script setup lang="ts">
import { useId } from 'vue'
withDefaults(defineProps<{ animate?: boolean }>(), { animate: true })
const id = useId()
</script>

<template>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" class="rune-logo" :class="{ still: !animate }" aria-hidden="true" focusable="false">
  <defs>
    <path :id="`${id}-bolt`" d="M143.1 129.7 259.8 205.6 144.6 272.6 354 432 227.4 283.4 380.2 210.4 182 80z" stroke-linejoin="round"/>
    <linearGradient :id="`${id}-bg`" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#8EA2FF"/><stop offset="1" stop-color="#5D73E8"/></linearGradient>
    <clipPath :id="`${id}-stem`"><path d="M136 77h46v358h-46z"/></clipPath>
    <filter :id="`${id}-glow`" filterUnits="userSpaceOnUse" x="100" y="40" width="320" height="440"><feGaussianBlur stdDeviation="6"/></filter>
    <!-- Separate reveal widths preserve the original taper without exposing the elbow as the upright passes it. -->
    <mask :id="`${id}-reveal`" maskUnits="userSpaceOnUse" x="100" y="50" width="320" height="420">
      <path class="front" d="M159 90L320 208 186 278 354 432" pathLength="1" fill="none" stroke="white" stroke-width="132" stroke-linejoin="round"/>
    </mask>
  </defs>
  <rect width="512" height="512" rx="116" :fill="`url(#${id}-bg)`"/>
  <path class="stem" d="M159 435V77" pathLength="1" stroke="#1C1F33" stroke-width="46" :clip-path="`url(#${id}-stem)`"/>
  <use :href="`#${id}-bolt`" fill="#1C1F33" stroke="#1C1F33" stroke-width="6" :mask="`url(#${id}-reveal)`"/>
  <g :mask="`url(#${id}-reveal)`">
    <use :href="`#${id}-bolt`" class="flash glow" fill="#D4ECFF" stroke="#D4ECFF" stroke-width="12" :filter="`url(#${id}-glow)`"/>
    <use :href="`#${id}-bolt`" class="flash" fill="#F4FAFF" stroke="#F4FAFF" stroke-width="6"/>
  </g>
</svg>
</template>

<style scoped>

    .stem { stroke-dasharray:1; animation: upright 1s linear both; }
    .front { stroke-dasharray:1; animation: front 1s linear both; }
    .flash { opacity:0; animation: flash 1s linear both; }
    @keyframes upright { 0%,2% {stroke-dashoffset:1} 20%,100% {stroke-dashoffset:0} }
    @keyframes front { 0%,20% {stroke-dashoffset:1} 26%,100% {stroke-dashoffset:0} }
    @keyframes flash { 0%,19% {opacity:0} 21%,27% {opacity:1} 32% {opacity:.65} 48%,100% {opacity:0} }
    @media (prefers-reduced-motion:reduce) {
      .stem,.front {animation:none;stroke-dashoffset:0}
      .flash {animation:none;opacity:0}
    }

.rune-logo { display:block; width:100%; height:auto; }
.still .stem,.still .front {animation:none;stroke-dashoffset:0}
.still .flash {animation:none;opacity:0}
</style>
