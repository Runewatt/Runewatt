<script setup lang="ts">
import { computed } from 'vue'
import Icon from '@/components/Icon.vue'
import type { IconName } from '@/components/icons'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'

interface Forecast {
  datetime: string
  condition?: string
  temperature?: number
  templow?: number
  precipitation_probability?: number
}

const props = defineProps<{ card: Card }>()
const hass = useHass()
const e = computed(() => (props.card.entity ? hass.entities[props.card.entity] : undefined))
const a = computed(() => e.value?.attributes ?? {})
const unit = computed(() => String(a.value.temperature_unit ?? '°'))
const mode = computed(() => props.card.options?.forecast ?? 'daily')

const ICON: Record<string, IconName> = {
  sunny: 'sun', 'clear-night': 'moon', partlycloudy: 'cloud', cloudy: 'cloud', fog: 'cloud', windy: 'cloud', 'windy-variant': 'cloud',
  rainy: 'droplet', pouring: 'droplet', snowy: 'snow', 'snowy-rainy': 'snow', hail: 'snow', lightning: 'bolt', 'lightning-rainy': 'bolt', exceptional: 'alert',
}
const LABEL: Record<string, string> = {
  sunny: 'Sunny', 'clear-night': 'Clear', partlycloudy: 'Partly cloudy', cloudy: 'Cloudy', fog: 'Fog', windy: 'Windy', 'windy-variant': 'Windy',
  rainy: 'Rain', pouring: 'Heavy rain', snowy: 'Snow', 'snowy-rainy': 'Sleet', hail: 'Hail', lightning: 'Thunder', 'lightning-rainy': 'Storms', exceptional: 'Warning',
}
const icon = (c?: string): IconName => ICON[c ?? ''] ?? 'cloud'
const forecast = computed<Forecast[]>(() => {
  if (mode.value === 'none') return []
  const key = mode.value === 'hourly' ? 'forecast_hourly' : 'forecast'
  const list = (a.value[key] ?? (mode.value === 'hourly' ? [] : a.value.forecast)) as Forecast[] | undefined
  return Array.isArray(list) ? list.slice(0, props.card.options?.days ?? 5) : []
})
const when = (iso: string) =>
  mode.value === 'hourly' ? new Date(iso).toLocaleTimeString(undefined, { hour: 'numeric' }) : new Date(iso).toLocaleDateString(undefined, { weekday: 'short' })
const temp = (n?: number) => (typeof n === 'number' ? `${Math.round(n)}°` : '—')
</script>

<template>
  <div class="dcard weather">
    <template v-if="e">
      <div class="now">
        <span class="big-ic"><Icon :name="icon(e.state)" :size="40" /></span>
        <div class="txt">
          <span class="t">{{ temp(Number(a.temperature)) }}<small>{{ unit.replace('°', '') }}</small></span>
          <span class="dcard-state">{{ LABEL[e.state] ?? e.state }}<template v-if="card.title"> · {{ card.title }}</template></span>
        </div>
        <dl class="meta">
          <template v-if="a.humidity !== undefined"><dt>Humidity</dt><dd>{{ a.humidity }}%</dd></template>
          <template v-if="a.wind_speed !== undefined"><dt>Wind</dt><dd>{{ a.wind_speed }} {{ a.wind_speed_unit ?? '' }}</dd></template>
        </dl>
      </div>
      <ol v-if="forecast.length" class="fc">
        <li v-for="f in forecast" :key="f.datetime">
          <span class="d">{{ when(f.datetime) }}</span>
          <Icon :name="icon(f.condition)" :size="20" />
          <span class="hi">{{ temp(f.temperature) }}</span>
          <span v-if="f.templow !== undefined" class="lo">{{ temp(f.templow) }}</span>
        </li>
      </ol>
    </template>
    <div v-else class="dcard-missing">Weather unavailable</div>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.weather {
  justify-content: space-between;
}
.now {
  display: flex;
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
}
.big-ic {
  color: var(--state-light, var(--warn));
}
.txt {
  display: grid;
  flex: 1;
}
.t {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  font-size: 2.4rem;
  line-height: 1;
}
.t small {
  font-size: 0.45em;
  color: var(--ink-muted);
  margin-left: 2px;
}
.meta {
  display: grid;
  grid-template-columns: auto auto;
  gap: 2px 10px;
  font-size: var(--t-xs);
}
.meta dt {
  color: var(--ink-muted);
}
.meta dd {
  font-weight: 700;
  text-align: right;
}
.fc {
  list-style: none;
  display: grid;
  grid-auto-flow: column;
  grid-auto-columns: minmax(0, 1fr);
  gap: 4px;
  text-align: center;
}
.fc li {
  display: grid;
  justify-items: center;
  gap: 3px;
  font-size: var(--t-xs);
}
.d {
  color: var(--ink-muted);
  font-weight: 700;
}
.hi {
  font-weight: 700;
}
.lo {
  color: var(--ink-muted);
}
@container (max-width: 300px) {
  .meta {
    display: none;
  }
}
</style>
