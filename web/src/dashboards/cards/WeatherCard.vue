<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import type { IconName } from '@/components/icons'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { locale, t } from '@/i18n'
import { weatherWord } from '@/utils/entity'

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
const unavailable = computed(() => ['unavailable', 'unknown'].includes(e.value?.state ?? 'unavailable'))
const attribution = computed(() => typeof a.value.attribution === 'string' ? a.value.attribution : '')
const link = (value: unknown) => {
  if (typeof value !== 'string') return undefined
  try { const url = new URL(value); return url.protocol === 'https:' && !url.username && !url.password ? url.href : undefined } catch { return undefined }
}

const ICON: Record<string, IconName> = {
  sunny: 'sun', 'clear-night': 'moon', partlycloudy: 'cloud', cloudy: 'cloud', fog: 'cloud', windy: 'cloud', 'windy-variant': 'cloud',
  rainy: 'droplet', pouring: 'droplet', snowy: 'snow', 'snowy-rainy': 'snow', hail: 'snow', lightning: 'bolt', 'lightning-rainy': 'bolt', exceptional: 'alert',
}
const icon = (c?: string): IconName => ICON[c ?? ''] ?? 'cloud'
/** Forecasts from `weather/subscribe_forecast`: a Home Assistant weather entity no longer keeps
 *  them in its attributes. Null until they come, and on a server without the command. */
const live = ref<Forecast[] | null>(null)
watch(
  () => [props.card.entity, mode.value, hass.conn] as const,
  ([entity, m, conn], _, onCleanup) => {
    live.value = null
    if (!entity || !conn || m === 'none') return
    let stop: (() => Promise<void>) | null = null
    let done = false
    onCleanup(() => {
      done = true
      void stop?.()
    })
    conn
      .subscribeMessage<{ forecast: Forecast[] | null }>((ev) => (live.value = ev.forecast ?? []), {
        type: 'weather/subscribe_forecast',
        entity_id: entity,
        forecast_type: m === 'hourly' ? 'hourly' : 'daily',
      })
      .then((unsubscribe) => (done ? void unsubscribe() : (stop = unsubscribe)))
      // An older server, or an entity without this kind of forecast: its attributes, if any.
      .catch(() => {})
  },
  { immediate: true },
)
const forecast = computed<Forecast[]>(() => {
  if (mode.value === 'none') return []
  const key = mode.value === 'hourly' ? 'forecast_hourly' : 'forecast'
  const list = live.value ?? ((a.value[key] ?? (mode.value === 'hourly' ? [] : a.value.forecast)) as Forecast[] | undefined)
  return Array.isArray(list) ? list.slice(0, props.card.options?.days ?? 5) : []
})
const when = (iso: string) => {
  const date = new Date(iso)
  if (!Number.isFinite(date.getTime())) return '—'
  if (mode.value === 'hourly') return date.toLocaleTimeString(locale.value, { hour: 'numeric' })
  // A provider's calendar day is not midnight UTC converted into the browser's zone.
  return date.toLocaleDateString(locale.value, { weekday: 'short', ...(/^\d{4}-\d{2}-\d{2}$/.test(iso) ? { timeZone: 'UTC' } : {}) })
}
const temp = (n?: number) => (typeof n === 'number' && Number.isFinite(n) ? `${Math.round(n)}°` : '—')
</script>

<template>
  <div class="dcard weather">
    <template v-if="e">
      <div class="now">
        <span class="big-ic"><Icon :name="icon(e.state)" :size="40" /></span>
        <div class="txt">
          <span class="t">{{ temp(unavailable || a.temperature == null ? undefined : Number(a.temperature)) }}<small>{{ unit.replace('°', '') }}</small></span>
          <span class="dcard-state">{{ weatherWord(e.state) }}<template v-if="card.title"> · {{ card.title }}</template></span>
        </div>
        <dl class="meta">
          <template v-if="a.humidity !== undefined"><dt>{{ t('wx.humidity') }}</dt><dd>{{ a.humidity }}%</dd></template>
          <template v-if="a.wind_speed !== undefined"><dt>{{ t('wx.wind') }}</dt><dd>{{ a.wind_speed }} {{ a.wind_speed_unit ?? '' }}</dd></template>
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
      <div v-if="attribution || a.refresh_error || a.stale" class="source">
        <span v-if="a.stale">{{ t('wx.stale') }}</span>
        <span v-else-if="a.refresh_error">{{ t('wx.refresh_failed') }}</span>
        <a v-if="attribution && link(a.attribution_url)" :href="link(a.attribution_url)" target="_blank" rel="noopener noreferrer">{{ attribution }}</a>
        <span v-else-if="attribution">{{ attribution }}</span>
        <a v-if="typeof a.data_license === 'string' && link(a.data_license_url)" :href="link(a.data_license_url)" target="_blank" rel="noopener noreferrer">{{ a.data_license }}</a>
      </div>
    </template>
    <div v-else class="dcard-missing">{{ t('wx.unavailable') }}</div>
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
  font-weight: var(--weight-strong);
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
  font-weight: var(--weight-strong);
}
.hi {
  font-weight: var(--weight-strong);
}
.lo {
  color: var(--ink-muted);
}
.source { display: flex; flex-wrap: wrap; gap: 4px 10px; font-size: var(--t-xs); color: var(--ink-muted); overflow-wrap: anywhere; }
.source a { color: inherit; }
@container (max-width: 300px) {
  .meta {
    display: none;
  }
}
</style>
