// Keeping the screen on for a wall tablet (Settings › This device; docs/ui.md, "The app"). The browser lets go
// of the lock whenever the page is hidden, so it's asked for again each time the page comes back. Kept per
// device: a phone shouldn't stay lit because the hallway tablet does.
import { reactive } from 'vue'
import { loadJSON, saveJSON } from '@/utils/storage'

const KEY = 'runewatt.awake.v1'

export const awake = reactive({
  /** The browser can keep the screen on (Screen Wake Lock: Chrome, Edge, Safari 16.4+, Firefox 126+). */
  supported: typeof navigator !== 'undefined' && 'wakeLock' in navigator,
  /** Asked for on this device. */
  on: false,
  /** The screen is being kept on right now. */
  held: false,
})

let lock: WakeLockSentinel | null = null
let asking = false

async function acquire() {
  if (!awake.on || !awake.supported || lock || asking || document.visibilityState !== 'visible') return
  asking = true
  try {
    const l = await navigator.wakeLock.request('screen')
    // Turned off while the browser was answering.
    if (!(awake.on as boolean)) {
      await l.release()
      return
    }
    lock = l
    awake.held = true
    l.addEventListener('release', () => {
      if (lock === l) lock = null
      awake.held = false
    })
  } catch {
    // Refused: low battery, power saving, or a page the browser doesn't think is in use.
    awake.held = false
  } finally {
    asking = false
  }
}

/** Keep the screen on while Runewatt is open on this device, or stop. */
export function setAwake(on: boolean) {
  awake.on = on
  saveJSON(KEY, on ? true : null)
  if (on) return acquire()
  const l = lock
  lock = null
  awake.held = false
  return l?.release()
}

/** Picks up this device's choice; call once at startup. */
export function startWakeLock() {
  awake.on = loadJSON<boolean>(KEY, false) === true
  document.addEventListener('visibilitychange', () => void acquire())
  return acquire()
}

/** Whether the page can go full screen (not on an iPhone). */
export function canFullScreen(): boolean {
  return typeof document !== 'undefined' && document.fullscreenEnabled === true
}

/** Full screen, or back. */
export function toggleFullScreen() {
  if (document.fullscreenElement) return document.exitFullscreen()
  return document.documentElement.requestFullscreen({ navigationUI: 'hide' }).catch(() => undefined)
}
