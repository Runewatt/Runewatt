<script setup lang="ts">
import { computed, onMounted, onBeforeUnmount, ref } from 'vue'
import { useHass } from '@/stores/hass'
import { locale, num, t } from '@/i18n'
import { seriesSummary } from '@/utils/chartText'

interface Sample {
  seq: number; at: number; process_cpu: number | null; process_memory: number | null
  host_cpu: number; host_memory: number; host_memory_total: number; cpu_capacity: number
  container_cpu: number | null; container_memory: number | null; container_memory_limit: number | null
}
const hass = useHass()
const samples = ref<Sample[]>([])
const error = ref('')
let generation: number | undefined
const latest = computed(() => samples.value.at(-1))
let timer: ReturnType<typeof setTimeout> | undefined
let active = true
async function poll() {
  try {
    if (!hass.conn) return
    const result = await hass.conn.sendMessagePromise<{ generation?: number; reset: boolean; samples: Sample[] }>({ type: 'runewatt/performance', after: latest.value?.seq ?? 0, generation })
    if (!active) return
    samples.value = [...(result.reset ? [] : samples.value), ...result.samples].slice(-300)
    generation = result.generation
    error.value = ''
  } catch (e) { if (active) error.value = e instanceof Error ? e.message : String(e) }
  finally { if (active) timer = setTimeout(poll, 2000) }
}
onMounted(poll)
onBeforeUnmount(() => { active = false; clearTimeout(timer) })
const percent = (n: number | null | undefined) => n == null ? t('pf.unavailable') : (n / 100).toLocaleString(locale.value, { style: 'percent', minimumFractionDigits: 1, maximumFractionDigits: 1 })
const bytes = (n: number | null | undefined) => n == null ? t('pf.unavailable') : n >= 1073741824 ? `${num(n / 1073741824, 2)} GiB` : `${num(n / 1048576, 1)} MiB`
function line(kind: 'cpu' | 'memory', source: 'process' | 'container') {
  return samples.value.flatMap((s) => {
    const n = kind === 'cpu' ? s[`${source}_cpu`] : s[`${source}_memory`]
    if (n == null) return []
    const value = kind === 'cpu' ? n : n / (latest.value?.container_memory_limit ?? latest.value?.host_memory_total ?? 1) * 100
    return [`${600 - ((latest.value?.at ?? s.at) - s.at) / 1000},${120 - Math.min(100, Math.max(0, value)) * 1.2}`]
  }).join(' ')
}
function summary(kind: 'cpu' | 'memory') {
  const pts = samples.value.flatMap((s) => {
    const n = kind === 'cpu' ? s.process_cpu : s.process_memory
    return n == null ? [] : [{ t: s.at, v: kind === 'cpu' ? n : n / 1048576 }]
  })
  return seriesSummary(pts, kind === 'cpu' ? '%' : 'MiB')
}
</script>
<template>
  <div class="performance">
    <p v-if="hass.mode === 'demo'" class="note">{{ t('pf.demo') }}</p>
    <p v-if="error" role="alert">{{ error }}</p>
    <p v-else-if="!latest">{{ t('pf.collecting') }}</p>
    <template v-if="latest">
      <div class="legend"><span class="process">{{ t('pf.process') }}</span><span v-if="latest.container_memory !== null" class="container">{{ t('pf.container') }}</span></div>
      <section v-for="kind in ['cpu', 'memory'] as const" :key="kind" class="chart">
        <div class="heading"><h2>{{ kind === 'cpu' ? t('pf.cpu') : t('pf.memory') }}</h2><strong>{{ kind === 'cpu' ? percent(latest.process_cpu) : bytes(latest.process_memory) }}</strong></div>
        <svg viewBox="0 0 600 120" preserveAspectRatio="none" role="img" :aria-label="`${kind === 'cpu' ? t('pf.chart_cpu') : t('pf.chart_memory')}. ${summary(kind)}`">
          <path d="M0 30H600 M0 60H600 M0 90H600" class="grid" />
          <polyline :points="line(kind, 'container')" class="container" />
          <polyline :points="line(kind, 'process')" class="process" />
        </svg>
        <div class="axis"><span>{{ t('pf.ago') }}</span><span>{{ t('pf.now') }}</span></div>
        <p v-if="kind === 'cpu'">{{ t('pf.cpu_note', { cores: num(latest.cpu_capacity, 2), container: percent(latest.container_cpu), host: percent(latest.host_cpu) }) }}</p>
        <p v-else>{{ latest.container_memory_limit !== null ? t('pf.mem_note_limit', { container: bytes(latest.container_memory), limit: bytes(latest.container_memory_limit), host: bytes(latest.host_memory), total: bytes(latest.host_memory_total) }) : t('pf.mem_note', { container: bytes(latest.container_memory), host: bytes(latest.host_memory), total: bytes(latest.host_memory_total) }) }}</p>
      </section>
      <p class="note">{{ t('pf.footer') }}</p>
    </template>
  </div>
</template>
<style scoped>
.performance { display: grid; gap: 20px; max-width: 1100px; }
.legend, .heading, .axis { display: flex; justify-content: space-between; gap: 16px; flex-wrap: wrap; }
.chart { padding: 24px; border: 1px solid var(--line); border-radius: var(--radius-l); background: var(--surface); }
.heading { align-items: baseline; margin-bottom: 20px; }
.heading h2 { font-size: var(--t-l); }.heading strong { font-size: var(--t-xl); }
svg { width: 100%; height: 180px; overflow: visible; }
polyline { fill: none; stroke-width: 2; vector-effect: non-scaling-stroke; }
.process { color: var(--selection); stroke: var(--selection); }
.container { color: var(--notice); stroke: var(--notice); stroke-dasharray: 5 3; }
.grid { stroke: var(--line); stroke-width: 1; fill: none; }
.axis, .note, .chart p { font-size: var(--t-s); color: var(--ink-muted); }
.chart p { margin-top: 12px; }
</style>
