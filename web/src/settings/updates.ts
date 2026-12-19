// What Runewatt's updates are doing, for Settings › Server › Updates and the line on About.
// Runewatt fetches the catalog once a day; Check now fetches it right away, updates official plugins as their setting
// says and downloads a newer Runewatt as the Updates setting says. Update now installs a newer Runewatt at once.
import { computed, ref, watch } from 'vue'
import { t } from '@/i18n'
import { markSeen } from '@/news'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { relativeTime } from '@/utils/entity'

/** `runewatt/updates/status`, `runewatt/updates/check` and `runewatt/updates/install`. */
export interface UpdatesView {
  running: string
  /** Runewatt can update itself on this machine (Linux). */
  supported: boolean
  mode: 'off' | 'nightly'
  hour: number
  /** The newest release the catalog names. */
  newest: string | null
  newer: boolean
  /** Downloaded and waiting for its restart. */
  downloaded: string | null
  download_failed: string | null
  /** When the catalog was last fetched (seconds since 1970). */
  checked_at: number | null
  problem: string | null
  /** What the last check did with each installed plugin that has a newer release (servers from v0.8.126). */
  plugins?: { at: number; plugins: PluginOutcome[] } | null
  /** `runewatt/updates/install` only: the release Runewatt is restarting into. */
  installing?: string
}

/** One plugin in the last check. */
export interface PluginOutcome {
  id: string
  from: string
  to: string
  /** `available`: it would update by itself, but automatic plugin updates are off (newer servers). */
  outcome: 'updated' | 'review' | 'available' | 'newer_runewatt' | 'failed'
  reason?: string
}

export const hourText = (h: number) => `${String(h).padStart(2, '0')}:00`

/** Loads the status on `load()`; a server before v0.8.125 has none, and only admins can read it. */
export function useUpdates() {
  const hass = useHass()
  const toasts = useToasts()
  const view = ref<UpdatesView | null>(null)
  const busy = ref(false)
  /** Update now was pressed and the server is downloading. */
  const installBusy = ref(false)
  /** The release Update now restarts into, until the server is back. */
  const installing = ref<string | null>(null)
  let wentAway = false

  async function load() {
    try {
      view.value = (await hass.conn?.sendMessagePromise<UpdatesView>({ type: 'runewatt/updates/status' })) ?? null
    } catch {
      view.value = null
    }
  }

  async function check() {
    markSeen('check-updates')
    busy.value = true
    try {
      view.value = (await hass.conn?.sendMessagePromise<UpdatesView>({ type: 'runewatt/updates/check' })) ?? view.value
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
    } finally {
      busy.value = false
    }
  }

  /** Update now: download the newest release if it isn't already, and restart into it. */
  async function install() {
    if (installBusy.value || installing.value) return
    installBusy.value = true
    try {
      const v = await hass.conn?.sendMessagePromise<UpdatesView>({ type: 'runewatt/updates/install' })
      if (v) {
        view.value = v
        installing.value = v.installing ?? v.newest
        wentAway = false
      }
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String((e as { message?: string })?.message ?? e), 'error')
    } finally {
      installBusy.value = false
    }
  }

  // The app reconnects by itself: the connection drops as the server restarts, then comes back on the new release.
  watch(() => hass.status, (s) => {
    if (!installing.value) return
    if (s !== 'connected') wentAway = true
    else if (wentAway) {
      installing.value = null
      void load()
    }
  })

  /** A newer Runewatt is out or downloaded, and this server can put it in place. */
  const canInstall = computed(() => {
    const v = view.value
    return !!v && v.supported && !installing.value && (!!v.downloaded || (v.newer && !!v.newest))
  })

  /** Whether a newer Runewatt is out, downloaded or failed: worth more attention than "up to date". */
  const pending = computed(() => !!view.value && (!!view.value.downloaded || (view.value.newer && !!view.value.newest)))

  const state = computed(() => {
    const v = view.value
    if (!v) return ''
    if (installing.value) return t('upd.restarting', { version: installing.value })
    if (v.downloaded) return v.mode === 'nightly' ? t('upd.waiting', { version: v.downloaded, hour: hourText(v.hour) }) : t('upd.available', { version: v.downloaded })
    if (!v.newer || !v.newest) return t('upd.current')
    if (!v.supported || v.mode === 'off') return t('upd.available', { version: v.newest })
    if (v.download_failed === v.newest) return t('upd.download_failed', { version: v.newest })
    return t('upd.out', { version: v.newest })
  })

  const checked = computed(() => {
    const at = view.value?.checked_at
    return at ? t('upd.checked', { when: relativeTime(new Date(at * 1000).toISOString()) }) : t('upd.never_checked')
  })

  return { view, busy, load, check, install, installBusy, installing, canInstall, pending, state, checked }
}
