<script setup lang="ts">
// The notifications that stay until dismissed (persistent_notification), newest first, from
// the bell in the navigation.
import Icon from './Icon.vue'
import Sheet from './Sheet.vue'
import MarkdownText from './MarkdownText.vue'
import NewPip from './NewPip.vue'
import { usePersistentNotes } from '@/stores/persistentNotes'
import { relativeTime } from '@/utils/entity'
import { t } from '@/i18n'

const notes = usePersistentNotes()
const close = () => (notes.open = false)
const fullTime = (iso: string) => new Date(iso).toLocaleString()
</script>

<template>
  <Sheet :open="notes.open" labelledby="notes-title" width="540px" @close="close">
    <div class="tray" data-testid="notes-tray">
      <div class="top">
        <h2 id="notes-title">{{ t('pn.title') }}<NewPip id="notes-in-app" /></h2>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" @click="close"><Icon name="close" /></button>
      </div>
      <ul v-if="notes.list.length" class="rows">
        <li v-for="n in notes.list" :key="n.notification_id" :data-note="n.notification_id">
          <div class="what">
            <strong v-if="n.title">{{ n.title }}</strong>
            <MarkdownText :text="n.message" />
            <small><time :datetime="n.created_at" :title="fullTime(n.created_at)">{{ relativeTime(n.created_at) }}</time></small>
          </div>
          <button type="button" class="btn" :aria-label="t('pn.dismiss_one', { title: n.title || n.notification_id })" @click="notes.dismiss(n.notification_id)">
            {{ t('pn.dismiss') }}
          </button>
        </li>
      </ul>
      <p v-else class="none">{{ t('pn.none') }}</p>
      <footer v-if="notes.list.length > 1">
        <button type="button" class="btn btn-primary" data-testid="notes-dismiss-all" @click="notes.dismissAll()">{{ t('pn.dismiss_all') }}</button>
      </footer>
    </div>
  </Sheet>
</template>

<style scoped>
.tray {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-height: 100%;
  padding: 24px;
}
.top {
  display: flex;
  align-items: center;
  gap: 10px;
}
.top h2 {
  margin: 0;
  font-size: var(--t-xl);
}
.icon-btn {
  margin-left: auto;
  background: none;
  border: 0;
  color: var(--ink-muted);
  cursor: pointer;
  padding: 4px;
}
.rows {
  flex: 1 1 auto;
  list-style: none;
  margin: 0;
  padding: 0;
}
.rows li {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: 12px;
  align-items: start;
  padding: 12px 2px;
}
.rows li + li {
  border-top: 1px solid var(--line);
}
.what {
  display: grid;
  gap: 4px;
  font-size: var(--t-s);
}
.what strong {
  font-size: var(--t-m);
  font-weight: calc(var(--weight-label) + 50);
}
.what small {
  color: var(--ink-faint);
  font-size: var(--t-xs);
}
.none {
  margin: 6px 0 12px;
  color: var(--ink-muted);
}
footer {
  display: flex;
  justify-content: flex-end;
  padding-top: 12px;
  border-top: 1px solid var(--line);
}
@media (max-width: 540px) {
  .tray { padding: 20px 16px; }
}
</style>
