import { computed } from 'vue'
import { useHass } from '@/stores/hass'

/** A short label for the connection ("Connected", "Reconnecting", ...), shown in the rail and the phone menu. */
export function useConnectionStatus() {
  const hass = useHass()
  const text = computed(() => {
    switch (hass.status) {
      case 'connected': return hass.mode === 'demo' ? 'Demo house' : 'Connected'
      case 'reconnecting': return 'Reconnecting'
      case 'connecting':
      case 'authenticating': return 'Connecting'
      default: return 'Offline'
    }
  })
  return { status: computed(() => hass.status), text }
}
