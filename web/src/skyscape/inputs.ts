// Where and when the sky is, and its weather: from the home's settings and weather entity, with
// the Appearance page's preview over them.
import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { useThemeStore } from '@/stores/theme'
import { skyPreview } from './preview'
import { pickWeather, previewWeather, readWeather } from './weather'

/** A place to put the sky when the home's location isn't set: on this device's time zone's meridian, at mid-latitude. */
export function guessPlace(tz: string, offsetMinutes: number): { lat: number; lon: number } {
  const south = /^(Australia|Antarctica)\/|^Pacific\/(Auckland|Chatham|Fiji)|^America\/(Sao_Paulo|Argentina|Santiago|Montevideo|Asuncion|La_Paz|Lima)|^Africa\/(Johannesburg|Maputo|Harare|Windhoek)/.test(tz)
  return { lat: south ? -33 : 42, lon: Math.max(-180, Math.min(180, -offsetMinutes / 4)) }
}

export function useSkyInputs() {
  const hass = useHass()
  const theme = useThemeStore()
  const browserTz = Intl.DateTimeFormat().resolvedOptions().timeZone
  const tz = computed(() => hass.config?.time_zone || browserTz)
  const place = computed(() => {
    const c = hass.config
    if (typeof c?.latitude === 'number' && typeof c?.longitude === 'number' && (c.latitude !== 0 || c.longitude !== 0)) {
      return { lat: c.latitude, lon: c.longitude, guessed: false }
    }
    return { ...guessPlace(browserTz, new Date().getTimezoneOffset()), guessed: true }
  })
  const weatherId = computed(() => pickWeather(hass.entities)?.entity_id ?? null)
  const weatherEntity = computed(() => (weatherId.value ? hass.entities[weatherId.value] : undefined))
  const live = computed(() => readWeather(weatherEntity.value))
  const weather = computed(() => skyPreview.custom ?? previewWeather(live.value, skyPreview.weather))
  const colors = computed(() => theme.active.backdrop?.colors ?? [])
  const active = computed(() => theme.active.backdrop?.pattern === 'skyscape')
  return { tz, place, weatherEntity, live, weather, colors, active }
}
