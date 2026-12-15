<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { locale, t } from '@/i18n'
import { vBusy } from '@/composables/busy'

interface Item { uid: string; summary: string; status: 'needs_action' | 'completed'; due?: string | null; description?: string; revision?: string }
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass()
const items = ref<Item[] | null>(null)
const failed = ref(false)
const busy = ref(false)
/** The control that started the change in `busy`: it shows a spinner until the list is read again; the others wait. */
const acting = ref('')
const loading = ref(false)
const uncertain = ref(false)
const showCompleted = ref(true)
const editor = ref<{ original: Item | null; title: string; description: string; dueKind: 'none' | 'date' | 'datetime'; due: string } | null>(null)
const editorForm = ref<HTMLFormElement | null>(null)
watch(editor, async value => {
  if (!value) return
  await nextTick()
  editorForm.value?.querySelector<HTMLElement>('input:not(:disabled), button:not(:disabled)')?.focus()
})
const visible = computed(() => items.value?.filter(i => showCompleted.value || i.status !== 'completed') ?? [])
const can = (flag: number) => (Number(props.entity.attributes.supported_features ?? 0) & flag) !== 0 && hass.mode !== 'share'
const usable = computed(() => !!hass.conn && !hass.stale && !['unavailable', 'unknown'].includes(props.entity.state) && items.value !== null && !failed.value)
const ready = computed(() => usable.value && !loading.value && !busy.value)
const held = (key: string) => busy.value && acting.value === key
const waits = (key: string) => (busy.value || loading.value) && !held(key)
let generation = 0
let received = 0
let refreshRead: (() => Promise<void>) | undefined
watch([() => props.entity.entity_id, () => hass.conn] as const, ([id, conn], _, cleanup) => {
  const current = ++generation
  items.value = null
  editor.value = null
  failed.value = false
  uncertain.value = false
  busy.value = false
  loading.value = false
  let stop: (() => Promise<void>) | undefined
  let done = false
  const accept = (event: { items: Item[] | null }) => {
    if (done) return
    received++
    failed.value = !Array.isArray(event.items)
    // Retain the last list during an outage, but prevent edits until a fresh read succeeds.
    if (Array.isArray(event.items)) items.value = event.items
  }
  cleanup(() => { done = true; generation++; void stop?.().catch(() => {}) })
  refreshRead = async () => {
    if (!conn || done || loading.value) return
    loading.value = true
    const before = received
    try {
      const result = await conn.sendMessagePromise<{ items: Item[] }>({ type: 'todo/item/list', entity_id: id })
      // A newer subscription event wins over an in-flight read.
      if (!done && before === received) accept(result)
    } catch { if (!done && before === received) failed.value = true }
    finally { if (generation === current) loading.value = false }
  }
  if (!conn) return
  conn.subscribeMessage<{ items: Item[] | null }>(accept, { type: 'todo/item/subscribe', entity_id: id })
    .then(unsubscribe => { if (done) void unsubscribe().catch(() => {}); else stop = unsubscribe })
    .catch(() => { if (!done) failed.value = true })
}, { immediate: true })

function open(item: Item | null) {
  editor.value = { original: item ? { ...item } : null, title: item?.summary ?? '', description: item?.description ?? '', dueKind: !item?.due ? 'none' : item.due.length === 10 ? 'date' : 'datetime', due: item?.due ?? '' }
}
const revision = (item: Item) => props.entity.attributes.supports_revision === true && item.revision ? { expected_revision: item.revision } : {}
async function change(key: string, service: string, data: Record<string, unknown>, closeEditor = false) {
  if (!ready.value) return
  const current = generation
  const id = props.entity.entity_id
  const refresh = refreshRead
  acting.value = key
  busy.value = true
  uncertain.value = false
  try {
    await hass.callService('todo', service, data, { entity_id: id }, { quiet: true })
    if (current === generation && closeEditor) editor.value = null
  } catch {
    // The server may already have applied a change. Keep drafts and never resend it.
    if (current === generation) uncertain.value = true
  } finally {
    // Busy until the list shows the change, so the pressed control doesn't come back early.
    if (current === generation) await refresh?.()
    if (current === generation) busy.value = false
  }
}
function save() {
  const draft = editor.value
  if (!draft || !draft.title.trim()) return
  const original = draft.original
  const data: Record<string, unknown> = original ? { item: original.uid, ...revision(original) } : { item: draft.title }
  if (original && draft.title !== original.summary) data.rename = draft.title
  if (can(64) && draft.description !== (original?.description ?? '')) data.description = draft.description
  const due = draft.dueKind === 'none' ? null : draft.due
  if (due !== (original?.due ?? null)) {
    if (draft.dueKind === 'datetime') data.due_datetime = due
    else data.due_date = due
  }
  if (original && Object.keys(data).every(key => ['item', 'expected_revision'].includes(key))) { editor.value = null; return }
  void change('save', original ? 'update_item' : 'add_item', data, true)
}
function dueLabel(due: string) {
  const date = new Date(due)
  if (!Number.isFinite(date.getTime())) return due
  return due.length === 10 ? date.toLocaleDateString(locale.value, { timeZone: 'UTC' }) : date.toLocaleString(locale.value, { timeZoneName: 'short' })
}
</script>

<template>
  <section class="tasks" :aria-label="t('todo.title')" :aria-busy="busy || loading">
    <div class="tools">
      <label><input v-model="showCompleted" type="checkbox" />{{ t('todo.show_completed') }}</label>
      <button v-busy="loading && !busy" type="button" :disabled="busy || !hass.conn" @click="refreshRead?.()">{{ t('todo.refresh') }}</button>
      <button v-if="can(1)" type="button" :disabled="!ready" @click="open(null)">{{ t('todo.add') }}</button>
    </div>
    <p v-if="uncertain" role="alert">{{ t('todo.unconfirmed') }}</p>
    <p v-if="failed" role="status">{{ t('todo.unavailable') }}</p>
    <p v-else-if="items === null" role="status">{{ t('todo.loading') }}</p>
    <p v-else-if="!visible.length">{{ t('todo.empty') }}</p>
    <ul>
      <li v-for="item in visible" :key="item.uid" :data-task="item.uid">
        <button class="check" type="button" role="checkbox" :aria-checked="item.status === 'completed'" :aria-label="t('todo.complete', { name: item.summary })"  v-busy="held(`check:${item.uid}`)" :disabled="!usable || !can(4) || waits(`check:${item.uid}`)" @click="change(`check:${item.uid}`, 'update_item', { item: item.uid, status: item.status === 'completed' ? 'needs_action' : 'completed', ...revision(item) })">{{ item.status === 'completed' ? '✓' : '○' }}</button>
        <div class="task-text"><span :class="{ completed: item.status === 'completed' }">{{ item.summary }}</span><small v-if="item.due">{{ t('todo.due', { date: dueLabel(item.due) }) }}</small><p v-if="item.description">{{ item.description }}</p></div>
        <button v-if="can(4) || can(2)" type="button" :disabled="!ready" :aria-label="t('todo.edit_named', { name: item.summary })" @click="open(item)">{{ t('todo.edit') }}</button>
      </li>
    </ul>
    <form v-if="editor" ref="editorForm" class="editor" @submit.prevent="save">
      <h3>{{ editor.original ? t('todo.edit') : t('todo.add') }}</h3>
      <label>{{ t('todo.name') }}<input v-model="editor.title" required maxlength="1024" :disabled="!!editor.original && !can(4)" :readonly="busy" /></label>
      <label v-if="can(64)">{{ t('todo.description') }}<textarea v-model="editor.description" rows="3" maxlength="8192" :readonly="busy" /></label>
      <template v-if="can(16) || can(32)">
        <label>{{ t('todo.due_kind') }}<select v-model="editor.dueKind" :disabled="busy" @change="editor.due = ''"><option value="none">{{ t('todo.no_due') }}</option><option v-if="can(16)" value="date">{{ t('todo.date') }}</option><option v-if="can(32)" value="datetime">{{ t('todo.datetime') }}</option></select></label>
        <label v-if="editor.dueKind !== 'none'">{{ editor.dueKind === 'date' ? t('todo.date') : t('todo.datetime') }}<input v-model="editor.due" :type="editor.dueKind === 'date' ? 'date' : 'text'" required :readonly="busy" :placeholder="editor.dueKind === 'datetime' ? '2026-12-25T09:00:00-05:00' : undefined" /><small v-if="editor.dueKind === 'datetime'">{{ t('todo.offset') }}</small></label>
      </template>
      <div class="tools">
        <button v-if="editor.original ? can(4) : can(1)" v-busy="held('save')" type="submit" :disabled="!usable || !editor.title.trim() || waits('save')">{{ t('todo.save') }}</button>
        <button type="button" :disabled="busy" @click="editor = null">{{ t('todo.cancel') }}</button>
        <button v-if="editor.original && can(2)" v-busy="held('remove')" class="remove" type="button" :disabled="!usable || waits('remove')" @click="change('remove', 'remove_item', { item: editor.original.uid, ...revision(editor.original) }, true)">{{ t('todo.delete') }}</button>
      </div>
    </form>
  </section>
</template>

<style scoped>
.tasks, .editor { display: grid; gap: 12px; min-width: 0; }
.tools { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
.tools label { display: flex; align-items: center; gap: 6px; margin-right: auto; }
button { padding: 8px 10px; border: 1px solid var(--line); border-radius: var(--radius-s); background: var(--surface-2); color: var(--ink); }
button:disabled { opacity: .5; cursor: default; }
ul { list-style: none; padding: 0; margin: 0; }
li { display: flex; align-items: flex-start; gap: 10px; padding: 12px 0; border-bottom: 1px solid var(--line); }
.check { flex: 0 0 38px; }
.task-text { flex: 1; min-width: 0; overflow-wrap: anywhere; }
.task-text small { display: block; }
.task-text p { white-space: pre-wrap; font-size: var(--t-s); margin-top: 4px; }
.completed { text-decoration: line-through; color: var(--ink-muted); }
small { color: var(--ink-muted); }
.editor { padding: 14px; border: 1px solid var(--line); border-radius: var(--radius-s); }
.editor label { display: grid; gap: 5px; }
.editor input, .editor textarea, .editor select { width: 100%; min-width: 0; box-sizing: border-box; padding: 8px; }
.remove { margin-left: auto; }
</style>
