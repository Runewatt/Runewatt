<script setup lang="ts">
// "Recently deleted" under the automations, scripts and scenes lists: what the server keeps for
// 30 days after a delete, each with Restore and Delete forever.
import Icon from './Icon.vue'
import NewPip from './NewPip.vue'
import { ago } from '@/automations/model'
import type { TrashedItem } from '@/utils/trash'
import { locale, t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

// The page's `@restore` and `@purge` handlers come in as props so the row can wait for what they return: the
// pressed button shows a spinner until the server answers.
const props = defineProps<{ items: TrashedItem[]; onRestore?: (id: string) => unknown; onPurge?: (id: string) => unknown }>()
const busy = useBusy()

const daysLeft = (iso: string) => Math.max(1, Math.ceil((Date.parse(iso) - Date.now()) / 86_400_000))

/** Restoring or deleting this one: the other button on its row waits. */
const rowBusy = (id: string) => busy.is(`restore:${id}`) || busy.is(`purge:${id}`)

function restore(x: TrashedItem) {
  if (rowBusy(x.id)) return
  void busy.run(`restore:${x.id}`, async () => { await props.onRestore?.(x.id) })
}
function purge(x: TrashedItem) {
  if (rowBusy(x.id) || !confirm(t('trash.purge_confirm', { name: x.name || x.id }))) return
  void busy.run(`purge:${x.id}`, async () => { await props.onPurge?.(x.id) })
}
</script>

<template>
  <details v-if="items.length" class="trash" data-testid="recently-deleted">
    <summary>
      <Icon name="trash" :size="16" />{{ t('trash.title') }} <span class="count">{{ items.length }}</span><NewPip id="undo-delete" />
    </summary>
    <p class="hint">{{ t('trash.hint') }}</p>
    <ul>
      <li v-for="x in items" :key="x.id" class="row" :data-trashed="x.id">
        <div class="what">
          <span class="name">{{ x.name || x.id }}</span>
          <span class="meta" :title="new Date(x.deleted.at).toLocaleString(locale)">{{ t('trash.meta', { when: ago(x.deleted.at), user: x.deleted.user_name, count: daysLeft(x.expires) }) }}</span>
        </div>
        <button v-busy="busy.is(`restore:${x.id}`)" type="button" class="btn btn-small" :disabled="busy.is(`purge:${x.id}`)" :aria-label="t('trash.restore_named', { name: x.name || x.id })" @click="restore(x)"><Icon name="undo" :size="14" />{{ t('trash.restore') }}</button>
        <button v-busy="busy.is(`purge:${x.id}`)" type="button" class="icon-btn" :disabled="busy.is(`restore:${x.id}`)" :aria-label="t('trash.purge_named', { name: x.name || x.id })" :title="t('trash.purge')" @click="purge(x)"><Icon name="close" :size="16" /></button>
      </li>
    </ul>
  </details>
</template>

<style scoped>
.trash {
  margin-top: 22px;
  border-radius: var(--radius-m);
  border: 1.5px dashed var(--line);
  padding: 4px 14px;
}
summary {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 44px;
  cursor: pointer;
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.count {
  font-size: var(--t-s);
}
.hint {
  font-size: var(--t-s);
  color: var(--ink-muted);
  margin-bottom: 8px;
}
ul {
  list-style: none;
  margin: 0 0 10px;
  padding: 0;
  display: grid;
  gap: 6px;
}
.row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto auto;
  align-items: center;
  gap: 10px;
  padding: 8px 10px;
  border-radius: var(--radius-s);
  background: var(--surface);
}
.what {
  display: grid;
  min-width: 0;
}
.name {
  font-weight: var(--weight-strong);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.meta {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.icon-btn {
  width: 40px;
  height: 40px;
}
</style>
