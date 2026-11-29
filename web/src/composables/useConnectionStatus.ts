import { computed } from 'vue'
import { useHass } from '@/stores/hass'

/** A short label for the connection ("Connected", "Reconnecting", ...), shown in the rail and the phone menu. */
export function useConnectionStatus() {
  const hass = useHass()
  // Showing the last-known state: offline, however each attempt to reconnect is going.
  const status = computed(() => (hass.offline ? 'closed' : hass.status))
  const text = computed(() => {
    switch (status.value) {
      case 'connected': return hass.mode === 'demo' ? 'Demo house' : 'Connected'
      case 'reconnecting': return 'Reconnecting'
      case 'connecting':
      case 'authenticating': return 'Connecting'
      default: return 'Offline'
    }
  })
  return { status, text }
}
