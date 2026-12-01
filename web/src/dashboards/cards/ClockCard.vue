<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import type { Card } from '../types'
import { locale } from '@/i18n'

const props = defineProps<{ card: Card }>()
const now = ref(new Date())
let timer: ReturnType<typeof setInterval> | null = null
onMounted(() => (timer = setInterval(() => (now.value = new Date()), props.card.options?.seconds ? 1000 : 15_000)))
onBeforeUnmount(() => timer && clearInterval(timer))

const tz = computed(() => {
  const z = props.card.options?.time_zone
  if (!z) return undefined
  try {
    new Intl.DateTimeFormat(undefined, { timeZone: z })
    return z
  } catch {
    return undefined
  }
})
const parts = computed(() => {
  // Fixed to en-US: these parts are read back as numbers for the hands.
  const f = new Intl.DateTimeFormat('en-US', { hour: 'numeric', minute: '2-digit', second: '2-digit', hourCycle: 'h23', timeZone: tz.value })
  const p = Object.fromEntries(f.formatToParts(now.value).map((x) => [x.type, x.value]))
  return { h: Number(p.hour) % 24, m: Number(p.minute), s: Number(p.second) }
})
const time = computed(() =>
  new Intl.DateTimeFormat(locale.value, { hour: 'numeric', minute: '2-digit', ...(props.card.options?.seconds ? { second: '2-digit' } : {}), timeZone: tz.value }).format(now.value),
)
const date = computed(() => new Intl.DateTimeFormat(locale.value, { weekday: 'long', month: 'long', day: 'numeric', timeZone: tz.value }).format(now.value))
const place = computed(() => props.card.title || (tz.value ? tz.value.split('/').pop()!.replace(/_/g, ' ') : ''))
const analog = computed(() => props.card.options?.style === 'analog')
const hand = (deg: number) => ({ transform: `rotate(${deg}deg)` })
</script>

<template>
  <div class="dcard clock" :class="{ analog }">
    <span v-if="place" class="dcard-title">{{ place }}</span>
    <svg v-if="analog" class="face" viewBox="-50 -50 100 100" role="img" :aria-label="time">
      <circle r="47" class="rim" />
      <line v-for="i in 12" :key="i" class="tick" :class="{ major: i % 3 === 0 }" y1="-41" :y2="i % 3 === 0 ? -35 : -38" :transform="`rotate(${i * 30})`" />
      <line class="h" y1="4" y2="-22" :style="hand((parts.h % 12) * 30 + parts.m / 2)" />
      <line class="m" y1="5" y2="-33" :style="hand(parts.m * 6 + parts.s / 10)" />
      <line v-if="card.options?.seconds" class="s" y1="8" y2="-38" :style="hand(parts.s * 6)" />
      <circle r="2.6" class="pin" />
    </svg>
    <span v-else class="time">{{ time }}</span>
    <span v-if="card.options?.date !== false" class="date">{{ date }}</span>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.clock {
  justify-content: center;
  gap: 4px;
}
.time {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: clamp(2rem, 18cqi, 4.6rem);
  line-height: 1;
  letter-spacing: -0.02em;
  font-variant-numeric: tabular-nums;
}
.date {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.analog {
  align-items: center;
  text-align: center;
}
.face {
  width: min(100%, 140px);
  flex: 1;
  max-height: 140px;
}
.rim {
  fill: var(--surface-2);
  stroke: var(--line);
  stroke-width: 1.5;
}
.tick {
  stroke: var(--ink-muted);
  stroke-width: 1.2;
  stroke-linecap: round;
}
.tick.major {
  stroke: var(--ink);
  stroke-width: 2;
}
.h,
.m,
.s {
  stroke-linecap: round;
  transform-origin: 0 0;
}
.h {
  stroke: var(--ink);
  stroke-width: 4;
}
.m {
  stroke: var(--ink);
  stroke-width: 2.6;
}
.s {
  stroke: var(--accent);
  stroke-width: 1.2;
}
.pin {
  fill: var(--accent);
}
</style>
