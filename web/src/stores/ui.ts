import { defineStore } from 'pinia'
import { ref } from 'vue'

export const useUi = defineStore('ui', () => {
  const drawerEntity = ref<string | null>(null)
  const paletteOpen = ref(false)
  /** The phone menu (hamburger drawer). */
  const menuOpen = ref(false)
  /** Asks the dashboard view to open its New dashboard sheet (from the phone menu). */
  const newDashboard = ref(false)
  /** A share link asking for its PIN (see PinSheet). */
  const pinAsk = ref<{ title: string; error?: string; resolve: (pin: string | null) => void } | null>(null)
  let returnFocus: HTMLElement | null = null

  /** Ask for the share link's PIN; null when cancelled. */
  function askPin(title: string, error?: string): Promise<string | null> {
    pinAsk.value?.resolve(null)
    return new Promise((resolve) => {
      pinAsk.value = {
        title,
        error,
        resolve: (pin) => {
          pinAsk.value = null
          resolve(pin)
        },
      }
    })
  }

  function openEntity(id: string) {
    returnFocus = document.activeElement as HTMLElement | null
    drawerEntity.value = id
  }
  function closeEntity() {
    drawerEntity.value = null
    returnFocus?.focus?.()
    returnFocus = null
  }
  return { drawerEntity, paletteOpen, menuOpen, newDashboard, pinAsk, askPin, openEntity, closeEntity }
})
