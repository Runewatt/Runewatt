<script setup lang="ts">
import SecretValue from '@/components/settings/SecretValue.vue'
import { computed, onMounted, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import { useHass } from '@/stores/hass'
import { useServerSettings } from '@/stores/settings'
import { useToasts } from '@/stores/toasts'
import { sentence } from '@/stores/accounts'
import NewPip from '@/components/NewPip.vue'
import { useBusy, vBusy } from '@/composables/busy'
import { locale, slotted, t, type Key } from '@/i18n'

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

/** Where copies go off the machine, and how the last one went (`offsite` in the list). */
interface Offsite {
  kind: string
  place: string | null
  problem: string | null
  keep: number
  last: { at: string; name?: string; error?: string } | null
}

/** `runewatt/backups/list`. */
interface BackupsView {
  folder: string
  backups: Backup[]
  key: { saved: boolean; id: string | null; shown: boolean }
  next: string | null
  due: boolean
  last: { at: string; scheduled: boolean; name?: string; error?: string } | null
  /** Servers before v0.3.68 have none. */
  offsite?: Offsite
}

const hass = useHass()
const settings = useServerSettings()
const toasts = useToasts()
const view = ref<BackupsView | null>(null)
const unsupported = ref(false)
const making = ref(false)
const withHistory = ref(false)
const shownKey = ref<string | null>(null)
/** Show key, delete and see off-site, while they wait for the server. */
const busy = useBusy()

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

/** Commands a sentence shows as code, by the slot it puts them in. */
const CODE: Record<string, string> = {
  create: 'runewatt backup create',
  keycmd: 'runewatt backup key',
  docker: 'docker logs',
  journal: 'journalctl -u runewatt',
  before: '.before-restore-',
}
const coded = (key: Key, args?: Record<string, string | number>) => slotted(t(key, args))

const why = (e: unknown) => (e as { message?: string })?.message ?? String(e)

async function makeNow() {
  const c = hass.conn
  if (!c || making.value) return
  making.value = true
  try {
    await c.sendMessagePromise({ type: 'runewatt/backups/create', history: withHistory.value })
    toasts.push(t('bk.made'), 'success')
  } catch (e) {
    toasts.push(t('bk.failed', { why: why(e) }), 'error')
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
  if (!c || !confirm(t('bk.delete_q', { when: when(b) }))) return
  try {
    await c.sendMessagePromise({ type: 'runewatt/backups/delete', name: b.name })
  } catch (e) {
    toasts.push(why(e), 'error')
  }
  void load()
}

const downloading = ref<string | null>(null)
async function download(b: Backup) {
  if (downloading.value) return
  downloading.value = b.name
  try {
    const s = await hass.freshHttpSession()
    if (!s) return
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
    toasts.push(t('bk.dl_failed', { why: why(e) }), 'error')
  } finally {
    downloading.value = null
  }
}

// ---- restoring (docs/backups.md#from-the-web-app) ----
/** The backup being restored: asks for its key first. */
const restoring = ref<Backup | null>(null)
const restoreKey = ref('')
const restoreError = ref('')
const restoreBusy = ref(false)
// A backup this server didn't make (uploaded, or fetched from off-site) also takes the code Runewatt writes to its log.
const needsCode = ref(false)
const restoreCode = ref('')
/** Restored: Runewatt is restarting. 'late' once it's taking longer than it should. */
const restarting = ref<null | 'waiting' | 'late'>(null)

function askRestore(b: Backup) {
  restoring.value = b
  restoreKey.value = ''
  restoreError.value = ''
  needsCode.value = false
  restoreCode.value = ''
}

async function restoreNow() {
  const c = hass.conn
  const b = restoring.value
  if (!c || !b) return
  if (restoreBusy.value) return
  if (!restoreKey.value.trim()) {
    restoreError.value = t('bk.need_key')
    return
  }
  restoreBusy.value = true
  restoreError.value = ''
  try {
    const base = (await hass.freshHttpSession())?.baseUrl ?? location.origin
    const code = needsCode.value && restoreCode.value.trim() ? { code: restoreCode.value.trim() } : {}
    await c.sendMessagePromise({ type: 'runewatt/backups/restore', name: b.name, key: restoreKey.value.trim(), ...code })
    restoring.value = null
    restarting.value = 'waiting'
    void waitForRestart(base)
  } catch (e) {
    if ((e as { code?: string })?.code === 'needs_code') {
      // A new code is in the log now; the old one, if any, stopped working.
      restoreError.value = needsCode.value && restoreCode.value.trim() ? t('bk.wrong_code') : ''
      needsCode.value = true
      restoreCode.value = ''
    } else restoreError.value = sentence(e)
  } finally {
    restoreBusy.value = false
  }
}

/** Wait for Runewatt to stop and answer again, then load the restored house. */
async function waitForRestart(base: string, pollMs = 1000, lateAfterMs = 90_000) {
  const began = Date.now()
  const answers = async () => {
    try {
      await fetch(`${base}/api/`, { cache: 'no-store' })
      return true
    } catch {
      return false
    }
  }
  // First it goes away (the restart), then it comes back.
  let wentAway = false
  for (;;) {
    await new Promise((r) => setTimeout(r, pollMs))
    const up = await answers()
    if (!up) wentAway = true
    else if (wentAway || Date.now() - began > 15_000) break
    if (Date.now() - began > lateAfterMs) restarting.value = 'late'
  }
  location.reload()
}

const uploading = ref(false)
const fileInput = ref<HTMLInputElement | null>(null)
async function upload(e: Event) {
  const input = e.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = ''
  if (!file || uploading.value) return
  uploading.value = true
  try {
    const s = await hass.freshHttpSession()
    if (!s) return
    const res = await fetch(`${s.baseUrl}/api/runewatt/backups`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${s.token}`, 'Content-Type': 'application/octet-stream' },
      body: file,
    })
    const r = (await res.json().catch(() => ({}))) as { name?: string; message?: string }
    if (!res.ok || !r.name) throw new Error(r.message ?? `${res.status}`)
    await load()
    const b = view.value?.backups.find((x) => x.name === r.name)
    toasts.push(t('bk.uploaded'), 'success')
    if (b) askRestore(b)
  } catch (err) {
    toasts.push(t('bk.up_failed', { why: why(err) }), 'error')
  } finally {
    uploading.value = false
  }
}

// ---- off-site copies (docs/backups.md#off-site-copies) ----
const copying = ref(false)
/** What's off-site, once asked for. */
const offsiteList = ref<string[] | null>(null)
const fetching = ref<string | null>(null)
const offsiteOn = computed(() => !!view.value?.offsite && view.value.offsite.kind !== 'off')

async function copyNow() {
  const c = hass.conn
  if (!c || copying.value) return
  copying.value = true
  try {
    await c.sendMessagePromise({ type: 'runewatt/backups/offsite/copy' })
    toasts.push(t('bk.copied'), 'success')
    if (offsiteList.value) await seeOffsite()
  } catch (e) {
    toasts.push(t('bk.copy_failed', { why: why(e) }), 'error')
  } finally {
    copying.value = false
    void load()
  }
}

async function seeOffsite() {
  const c = hass.conn
  if (!c) return
  try {
    offsiteList.value = (await c.sendMessagePromise<{ backups: string[] }>({ type: 'runewatt/backups/offsite/list' })).backups
  } catch (e) {
    toasts.push(t('bk.see_failed', { why: why(e) }), 'error')
  }
}

/** Bring a copy back into the backup folder, then offer to restore it. */
async function bringBack(name: string) {
  const c = hass.conn
  if (!c || fetching.value) return
  fetching.value = name
  try {
    await c.sendMessagePromise({ type: 'runewatt/backups/offsite/fetch', name })
    await load()
    toasts.push(t('bk.brought'), 'success')
    const b = view.value?.backups.find((x) => x.name === name)
    if (b) askRestore(b)
  } catch (e) {
    toasts.push(t('bk.bring_failed', { why: why(e) }), 'error')
  } finally {
    fetching.value = null
  }
}

/** A backup's time from its name (`runewatt-20261128-030000.rwbackup`, in UTC). */
function nameTime(name: string): string {
  const m = /^runewatt-(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})/.exec(name)
  return m ? dateTime(`${m[1]}-${m[2]}-${m[3]}T${m[4]}:${m[5]}:${m[6]}Z`) : name
}

const offsiteStatus = computed(() => {
  const o = view.value?.offsite
  if (!o || o.kind === 'off') return null
  if (o.problem) return { bad: true, text: t('bk.os_problem', { problem: o.problem }) }
  if (o.last?.error) return { bad: true, text: t('bk.os_last_failed', { at: dateTime(o.last.at), error: o.last.error }) }
  if (o.last?.name) return { bad: false, text: t('bk.os_there', { from: nameTime(o.last.name), count: o.keep }) }
  return { bad: false, text: t('bk.os_soon') }
})

const dateTime = (iso: string) => new Date(iso).toLocaleString(locale.value, { dateStyle: 'medium', timeStyle: 'short' })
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
  return `${v.toLocaleString(locale.value, { maximumFractionDigits: v < 10 ? 1 : 0 })} ${units[i]}`
}

const status = computed(() => {
  const v = view.value
  if (!v) return null
  const l = v.last
  if (l?.error) return { bad: true, text: t('bk.last_failed', { at: dateTime(l.at), error: l.error }) }
  const newest = v.backups.find((b) => b.created)
  const parts = [newest?.created ? t('bk.last', { at: dateTime(newest.created) }) : t('bk.none_yet')]
  if (v.next) parts.push(v.due ? t('bk.next_due') : t('bk.next', { at: dateTime(v.next) }))
  else parts.push(t('bk.manual'))
  return { bad: false, text: parts.join(' ') }
})
</script>

<template>
  <p v-if="unsupported" class="note">
    <template v-for="(part, i) in coded('bk.unsupported')" :key="i"
      ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
    >
  </p>
  <section v-else-if="restarting" class="card key" :aria-label="t('bk.restoring_h')" data-testid="restarting" role="status">
    <h2>{{ t('bk.restoring_h') }}</h2>
    <p class="hint">{{ t('bk.restarting') }}</p>
    <p v-if="restarting === 'late'" class="hint" data-testid="restart-late">{{ t('bk.late') }}</p>
  </section>
  <template v-else-if="view">
    <section v-if="shownKey" class="card key" :aria-label="t('bk.key_h')">
      <h2>{{ t('bk.key_h') }}</h2>
      <p class="hint">
        <template v-for="(part, i) in coded('bk.key_p')" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
      </p>
      <div class="key-row">
        <SecretValue class="key-text" data-testid="backup-key" :value="shownKey" :label="t('bk.key_h')" />
        <CopyButton :text="shownKey" small />
      </div>
    </section>
    <section v-else-if="!view.key.shown" class="card key" :aria-label="t('bk.save_h')">
      <h2>{{ t('bk.save_h') }}</h2>
      <p class="hint">{{ t('bk.save_p') }}</p>
      <div>
        <button v-busy="busy.is('key')" type="button" class="btn btn-primary" @click="busy.run('key', showKey)"><Icon name="key" :size="18" />{{ t('bk.show_key') }}</button>
      </div>
    </section>

    <section class="card" :aria-label="t('bk.title')">
      <h2>{{ t('bk.title') }}<NewPip id="restore" /></h2>
      <p v-if="status" class="status" :class="{ bad: status.bad }" role="status">
        <Icon :name="status.bad ? 'alert' : 'check'" :size="18" />
        <span>{{ status.text }}</span>
      </p>
      <div class="make">
        <button v-busy="making" type="button" class="btn btn-primary" @click="makeNow">
          <Icon name="download" :size="18" />{{ t('bk.back_up') }}
        </button>
        <label class="check"><input data-1p-ignore v-model="withHistory" type="checkbox" /> {{ t('bk.with_history') }}</label>
      </div>
      <ul v-if="view.backups.length" class="list">
        <li v-for="b in view.backups" :key="b.name">
          <div class="what">
            <span class="date">{{ when(b) }}</span>
            <span class="meta">
              {{ size(b.size) }}<template v-if="b.history">{{ t('bk.m_history') }}</template
              ><template v-if="b.key_id && view.key.id && b.key_id !== view.key.id">{{ t('bk.m_key', { id: b.key_id }) }}</template
              ><template v-if="b.error">{{ t('bk.m_error', { error: b.error }) }}</template>
            </span>
          </div>
          <button v-busy="downloading === b.name" type="button" class="btn btn-small" @click="download(b)">
            <Icon name="download" :size="16" />{{ t('bk.download') }}
          </button>
          <button v-if="!b.error" type="button" class="btn btn-small" :data-testid="`restore-${b.name}`" @click="askRestore(b)">
            <Icon name="undo" :size="16" />{{ t('bk.restore') }}
          </button>
          <button v-busy="busy.is(`delete:${b.name}`)" type="button" class="icon-btn" :aria-label="t('bk.delete_aria', { when: when(b) })" @click="busy.run(`delete:${b.name}`, () => remove(b))">
            <Icon name="trash" :size="18" />
          </button>
        </li>
      </ul>
      <div class="make">
        <button v-busy="uploading" type="button" class="btn btn-small" data-testid="upload-backup" @click="fileInput?.click()">
          <Icon name="upload" :size="16" />{{ t('bk.upload') }}
        </button>
        <input data-1p-ignore ref="fileInput" type="file" accept=".rwbackup" hidden data-testid="upload-file" @change="upload" />
        <span class="hint">{{ t('bk.upload_hint') }}</span>
      </div>
      <p class="hint folder">
        <template v-for="(part, i) in coded('bk.folder')" :key="i"
          ><code v-if="part.slot">{{ view.folder }}</code><template v-else>{{ part.text }}</template></template
        ><template v-if="view.key.id">{{ t('bk.folder_key', { id: view.key.id }) }}</template
        ><template v-if="view.offsite && !offsiteOn">{{ t('bk.folder_offsite') }}</template>
      </p>
    </section>

    <section v-if="offsiteOn && view.offsite" class="card" :aria-label="t('bk.os_title')" data-testid="offsite">
      <h2>{{ t('bk.os_title') }}<NewPip id="offsite-backups" /></h2>
      <p v-if="offsiteStatus" class="status" :class="{ bad: offsiteStatus.bad }" role="status" data-testid="offsite-status">
        <Icon :name="offsiteStatus.bad ? 'alert' : 'check'" :size="18" />
        <span>{{ offsiteStatus.text }}</span>
      </p>
      <div class="make">
        <button v-busy="copying" type="button" class="btn btn-small" :disabled="!!view.offsite.problem" data-testid="offsite-copy" @click="copyNow">
          <Icon name="upload" :size="16" />{{ t('bk.copy_now') }}
        </button>
        <button v-busy="busy.is('see')" type="button" class="btn btn-small" :disabled="!!view.offsite.problem" data-testid="offsite-see" @click="busy.run('see', seeOffsite)">{{ t('bk.see') }}</button>
      </div>
      <ul v-if="offsiteList?.length" class="list" data-testid="offsite-list">
        <li v-for="n in offsiteList" :key="n">
          <div class="what">
            <span class="date">{{ nameTime(n) }}</span>
            <span class="meta">{{ view.backups.some((b) => b.name === n) ? t('bk.also_here') : t('bk.only_offsite') }}</span>
          </div>
          <button v-busy="fetching === n" type="button" class="btn btn-small" :data-testid="`offsite-fetch-${n}`" @click="bringBack(n)">
            <Icon name="download" :size="16" />{{ t('bk.bring_back') }}
          </button>
        </li>
      </ul>
      <p v-else-if="offsiteList" class="hint">{{ t('bk.nothing_there') }}</p>
      <p v-if="view.offsite.place && view.offsite.kind.startsWith('plugin:')" class="hint" data-testid="offsite-plugin">
        {{ t('bk.plugin_kept', { plugin: view.offsite.place }) }}
      </p>
      <p v-else-if="view.offsite.place" class="hint folder">
        <template v-for="(part, i) in coded('bk.place')" :key="i"
          ><code v-if="part.slot">{{ view.offsite.place }}</code><template v-else>{{ part.text }}</template></template
        >
      </p>
    </section>

    <section v-if="restoring" class="card danger-card" :aria-label="t('bk.restore_aria')" data-testid="restore-confirm">
      <h2>{{ t('bk.restore_q', { when: when(restoring) }) }}</h2>
      <p class="hint">
        <template v-for="(part, i) in coded(restoring.history ? 'bk.restore_p_h' : 'bk.restore_p')" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
      </p>
      <label class="field">
        <span>{{ restoring.key_id ? t('bk.key_label_id', { id: restoring.key_id }) : t('bk.key_label') }}</span>
        <input data-1p-ignore
          v-model="restoreKey"
          class="input"
          type="text"
          autocomplete="off"
          autocapitalize="characters"
          spellcheck="false"
          placeholder="ABCD-EFGH-…"
          data-testid="restore-key"
          @keydown.enter.prevent="restoreNow"
        />
      </label>
      <p class="hint">
        <template v-for="(part, i) in coded('bk.key_why')" :key="i"
          ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
        >
      </p>
      <template v-if="needsCode">
        <p class="hint" data-testid="restore-needs-code">
          <template v-for="(part, i) in coded('bk.needs_code')" :key="i"
            ><code v-if="part.slot">{{ CODE[part.slot] ?? part.text }}</code><template v-else>{{ part.text }}</template></template
          >
        </p>
        <label class="field">
          <span>{{ t('bk.code_label') }}</span>
          <input data-1p-ignore
            v-model="restoreCode"
            class="input"
            type="text"
            autocomplete="off"
            autocapitalize="characters"
            spellcheck="false"
            placeholder="ABCD-EFGH"
            data-testid="restore-code"
            @keydown.enter.prevent="restoreNow"
          />
        </label>
      </template>
      <p v-if="restoreError" class="error" role="alert">{{ restoreError }}</p>
      <div class="make">
        <button v-busy="restoreBusy" type="button" class="btn btn-danger" data-testid="restore-now" @click="restoreNow">
          <Icon name="undo" :size="18" />{{ t('bk.restore_now') }}
        </button>
        <button type="button" class="btn" :disabled="restoreBusy" @click="restoring = null">{{ t('gen.cancel') }}</button>
      </div>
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
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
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
  font-weight: var(--weight-strong);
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
  font-weight: var(--weight-strong);
}
.meta {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.folder code {
  word-break: break-all;
}
.danger-card {
  border-color: var(--danger);
}
.field {
  display: grid;
  gap: 6px;
}
.error {
  color: var(--danger);
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  margin: 0;
}
</style>
