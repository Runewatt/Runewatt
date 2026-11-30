import { computed } from 'vue'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'

/** A short label for the connection ("Connected", "Reconnecting", ...), shown in the rail and the phone menu. */
export function useConnectionStatus() {
  const hass = useHass()
  // Showing the last-known state: offline, however each attempt to reconnect is going.
  const status = computed(() => (hass.offline ? 'closed' : hass.status))
  const text = computed(() => {
    switch (status.value) {
      case 'connected': return hass.mode === 'demo' ? t('status.demo') : t('status.connected')
      case 'reconnecting': return t('status.reconnecting')
      case 'connecting':
      case 'authenticating': return t('status.connecting')
      default: return t('status.offline')
    }
  })
  return { status, text }
}
