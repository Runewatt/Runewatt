// What Runewatt's updates are doing, for Settings › Server › Updates and the line on About.
// Runewatt fetches the catalog once a day; Check now fetches it right away, updates official plugins as their setting
// says and downloads a newer Runewatt as the Updates setting says.
import { computed, ref } from 'vue'
import { t } from '@/i18n'
import { markSeen } from '@/news'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { relativeTime } from '@/utils/entity'

/** `runewatt/updates/status` and `runewatt/updates/check`. */
export interface UpdatesView {
  running: string
  /** Runewatt can update itself on this machine (Linux). */
  supported: boolean
  mode: 'off' | 'nightly' | 'now'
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

  /** Whether a newer Runewatt is out, downloaded or failed: worth more attention than "up to date". */
  const pending = computed(() => !!view.value && (!!view.value.downloaded || (view.value.newer && !!view.value.newest)))

  const state = computed(() => {
    const v = view.value
    if (!v) return ''
    if (v.downloaded) return v.mode === 'now' ? t('upd.restarting', { version: v.downloaded }) : t('upd.waiting', { version: v.downloaded, hour: hourText(v.hour) })
    if (!v.newer || !v.newest) return t('upd.current')
    if (!v.supported || v.mode === 'off') return t('upd.out_manual', { version: v.newest })
    if (v.download_failed === v.newest) return t('upd.download_failed', { version: v.newest })
    return t('upd.out', { version: v.newest })
  })

  const checked = computed(() => {
    const at = view.value?.checked_at
    return at ? t('upd.checked', { when: relativeTime(new Date(at * 1000).toISOString()) }) : t('upd.never_checked')
  })

  return { view, busy, load, check, pending, state, checked }
}
