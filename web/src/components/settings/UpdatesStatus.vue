<script setup lang="ts">
// Under Settings › Server › Updates: what's running, what's out, when the catalog was last checked, and Check now.
// Runewatt fetches the catalog once a day; Check now fetches it right away, updates official plugins as their setting
// says and downloads a newer Runewatt as the Updates setting says.
import { computed, onMounted, ref } from 'vue'
import NewPip from '@/components/NewPip.vue'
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
}

const hass = useHass()
const toasts = useToasts()
const view = ref<UpdatesView | null>(null)
const busy = ref(false)

onMounted(async () => {
  try {
    view.value = (await hass.conn?.sendMessagePromise<UpdatesView>({ type: 'runewatt/updates/status' })) ?? null
  } catch {
    // A server before v0.8.124 has no Check now.
  }
})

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

const hour = (h: number) => `${String(h).padStart(2, '0')}:00`

const state = computed(() => {
  const v = view.value
  if (!v) return ''
  if (v.downloaded) return v.mode === 'now' ? t('upd.restarting', { version: v.downloaded }) : t('upd.waiting', { version: v.downloaded, hour: hour(v.hour) })
  if (!v.newer || !v.newest) return t('upd.current')
  if (!v.supported || v.mode === 'off') return t('upd.out_manual', { version: v.newest })
  if (v.download_failed === v.newest) return t('upd.download_failed', { version: v.newest })
  return t('upd.out', { version: v.newest })
})

const checked = computed(() => {
  const at = view.value?.checked_at
  return at ? t('upd.checked', { when: relativeTime(new Date(at * 1000).toISOString()) }) : t('upd.never_checked')
})
</script>

<template>
  <div v-if="view" class="updates-status" data-testid="updates-status">
    <p>
      <span>{{ t('upd.running', { version: view.running }) }}</span>
      <strong data-testid="updates-state">{{ state }}</strong>
    </p>
    <p class="checked">{{ checked }}</p>
    <p v-if="view.problem" class="problem" role="alert">{{ t('upd.problem', { problem: view.problem }) }}</p>
    <div class="actions">
      <button class="btn" type="button" :disabled="busy" data-testid="check-updates" @click="check">
        {{ busy ? t('upd.checking') : t('upd.check') }}
      </button>
      <NewPip id="check-updates" />
    </div>
  </div>
</template>

<style scoped>
.updates-status {
  display: grid;
  gap: 4px;
  padding: 12px 0 16px;
  border-top: var(--outline);
}
.updates-status p {
  margin: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 4px 8px;
}
.checked {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.problem {
  color: var(--warn);
  font-size: var(--t-s);
}
.actions {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 8px;
}
</style>
