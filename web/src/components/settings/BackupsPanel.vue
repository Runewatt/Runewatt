<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { useToasts } from '@/stores/toasts'

/** One backup in `runewatt/backups/list`. */
interface Backup {
  name: string
  size: number
  created?: string
  runewatt?: string
  key_id?: string
  history: boolean
  error?: string
}

/** `runewatt/backups/list`. */
interface BackupsView {
  folder: string
  backups: Backup[]
  key: { saved: boolean; id: string | null; shown: boolean }
  next: string | null
  due: boolean
  last: { at: string; scheduled: boolean; name?: string; error?: string } | null
}

const hass = useHass()
const settings = useServerSettings()
const toasts = useToasts()
const view = ref<BackupsView | null>(null)
const unsupported = ref(false)
const making = ref(false)
const withHistory = ref(false)
const shownKey = ref<string | null>(null)

async function load() {
  const c = hass.conn
  if (!c) return
  try {
    view.value = await c.sendMessagePromise<BackupsView>({ type: 'runewatt/backups/list' })
  } catch {
    unsupported.value = true
  }
}
onMounted(() => void load())
// The folder or schedule changed: show the effect.
watch(
  () => settings.view,
  () => void load(),
)

const why = (e: unknown) => (e as { message?: string })?.message ?? String(e)

async function makeNow() {
  const c = hass.conn
  if (!c) return
  making.value = true
  try {
    await c.sendMessagePromise({ type: 'runewatt/backups/create', history: withHistory.value })
    toasts.push('Backup made', 'success')
  } catch (e) {
    toasts.push(`The backup failed: ${why(e)}`, 'error')
  } finally {
    making.value = false
    void load()
  }
}

async function showKey() {
  const c = hass.conn
  if (!c) return
  try {
    const r = await c.sendMessagePromise<{ key: string; id: string }>({ type: 'runewatt/backups/key' })
    shownKey.value = r.key
  } catch (e) {
    toasts.push(why(e), 'error')
  }
  void load()
}

async function remove(b: Backup) {
  const c = hass.conn
  if (!c || !confirm(`Delete the backup from ${when(b)}? This can't be undone.`)) return
  try {
    await c.sendMessagePromise({ type: 'runewatt/backups/delete', name: b.name })
  } catch (e) {
    toasts.push(why(e), 'error')
  }
  void load()
}

const downloading = ref<string | null>(null)
async function download(b: Backup) {
  const s = await hass.freshHttpSession()
  if (!s) return
  downloading.value = b.name
  try {
    const res = await fetch(`${s.baseUrl}/api/runewatt/backups/${encodeURIComponent(b.name)}`, {
      headers: { Authorization: `Bearer ${s.token}` },
    })
    if (!res.ok) throw new Error(`${res.status} ${await res.text()}`)
    const url = URL.createObjectURL(await res.blob())
    const a = document.createElement('a')
    a.href = url
    a.download = b.name
    a.click()
    setTimeout(() => URL.revokeObjectURL(url), 10_000)
  } catch (e) {
    toasts.push(`The download failed: ${why(e)}`, 'error')
  } finally {
    downloading.value = null
  }
}

const dateTime = (iso: string) => new Date(iso).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' })
const when = (b: Backup) => (b.created ? dateTime(b.created) : b.name)
function size(n: number) {
  if (n < 1024) return `${n} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let v = n / 1024
  let i = 0
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v.toLocaleString([], { maximumFractionDigits: v < 10 ? 1 : 0 })} ${units[i]}`
}

const status = computed(() => {
  const v = view.value
  if (!v) return null
  const l = v.last
  if (l?.error) return { bad: true, text: `The last backup, at ${dateTime(l.at)}, failed: ${l.error}` }
  const newest = v.backups.find((b) => b.created)
  const parts = [newest?.created ? `Last backup ${dateTime(newest.created)}.` : 'No backups yet.']
  if (v.next) parts.push(`Next ${v.due ? 'one is due now' : dateTime(v.next)}.`)
  else parts.push('Backups are made only when you ask.')
  return { bad: false, text: parts.join(' ') }
})
</script>

<template>
  <p v-if="unsupported" class="note">This server doesn't make backups from the web app. Use <code>runewatt backup create</code> on the server.</p>
  <template v-else-if="view">
    <section v-if="shownKey" class="card key" aria-label="Your backup key">
      <h2>Your backup key</h2>
      <p class="hint">
        Keep it somewhere other than this machine, such as a password manager. Restoring a backup on a new machine needs it. It isn't
        shown here again; on the server, <code>runewatt backup key</code> shows it.
      </p>
      <div class="key-row">
        <code class="key-text" data-testid="backup-key">{{ shownKey }}</code>
        <CopyButton :text="shownKey" small />
      </div>
    </section>
    <section v-else-if="!view.key.shown" class="card key" aria-label="Save your backup key">
      <h2>Save your backup key</h2>
      <p class="hint">
        Backups are encrypted with a key kept on this server. If the server is lost, the backups can only be opened with a copy of the
        key, so save one now. It's shown once.
      </p>
      <div>
        <button type="button" class="btn btn-primary" @click="showKey"><Icon name="key" :size="18" />Show the key</button>
      </div>
    </section>

    <section class="card" aria-label="Backups">
      <h2>Backups</h2>
      <p v-if="status" class="status" :class="{ bad: status.bad }" role="status">
        <Icon :name="status.bad ? 'alert' : 'check'" :size="18" />
        <span>{{ status.text }}</span>
      </p>
      <div class="make">
        <button type="button" class="btn btn-primary" :disabled="making" @click="makeNow">
          <Icon name="download" :size="18" />{{ making ? 'Backing up…' : 'Back up now' }}
        </button>
        <label class="check"><input v-model="withHistory" type="checkbox" /> With history and automation runs</label>
      </div>
      <ul v-if="view.backups.length" class="list">
        <li v-for="b in view.backups" :key="b.name">
          <div class="what">
            <span class="date">{{ when(b) }}</span>
            <span class="meta">
              {{ size(b.size) }}<template v-if="b.history"> · with history</template
              ><template v-if="b.key_id && view.key.id && b.key_id !== view.key.id"> · another key ({{ b.key_id }})</template
              ><template v-if="b.error"> · can't be read: {{ b.error }}</template>
            </span>
          </div>
          <button type="button" class="btn btn-small" :disabled="downloading === b.name" @click="download(b)">
            <Icon name="download" :size="16" />Download
          </button>
          <button type="button" class="icon-btn" :aria-label="`Delete the backup from ${when(b)}`" @click="remove(b)">
            <Icon name="trash" :size="18" />
          </button>
        </li>
      </ul>
      <p class="hint folder">
        In <code>{{ view.folder }}</code
        >. To restore one, stop Runewatt and run <code>runewatt backup restore &lt;file&gt;</code> on the server.
        <template v-if="view.key.id"> Backups here open with key {{ view.key.id }}.</template>
      </p>
    </section>
  </template>
</template>

<style scoped>
.card {
  display: grid;
  gap: 12px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  font-size: var(--t-l);
}
.key {
  border-color: var(--accent);
}
.note,
.hint {
  color: var(--ink-muted);
  margin: 0;
}
.hint {
  font-size: var(--t-s);
}
.key-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
}
.key-text {
  font-size: var(--t-m);
  word-break: break-all;
  user-select: all;
}
.status {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  margin: 0;
}
.status.bad {
  color: var(--danger);
  font-weight: 700;
}
.make {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px 20px;
}
.check {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 0;
  border-top: var(--outline);
}
.what {
  flex: 1;
  display: grid;
  min-width: 0;
}
.date {
  font-weight: 700;
}
.meta {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.folder code {
  word-break: break-all;
}
</style>
