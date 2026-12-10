<script setup lang="ts">
// A plugin's search box: the plugin answers a query with plain-text results, and each result
// carries the plugin's action buttons. Searching is a click (or Enter); actions ask first.
import { ref } from 'vue'
import type { PluginUi } from '../../../sdk/ui'
import type { UiComponent } from './types'
import { searchItems, type SearchItem } from './validation'
import { t } from '@/i18n'
const props = defineProps<{ definition: Extract<UiComponent, { type: 'search' }>; api: PluginUi }>()
const query = ref(''), items = ref<SearchItem[] | null>(null), busy = ref(false), message = ref(''), acting = ref('')
const why = (e: unknown) => (e instanceof Error ? e.message : String(e))
async function search() {
  if (busy.value) return
  busy.value = true
  message.value = ''
  try {
    const found = searchItems(await props.api.call(props.definition.service, { query: query.value.slice(0, 256) }))
    if (!found) throw new Error(t('pu.invalid'))
    items.value = found
  } catch (e) {
    message.value = why(e)
  } finally {
    busy.value = false
  }
}
async function act(item: SearchItem, action: { label: string; service: string }) {
  if (acting.value || !confirm(t('pu.confirm', { label: `${action.label}: ${item.title}`, service: action.service }))) return
  acting.value = `${item.id}\n${action.service}`
  message.value = ''
  try {
    await props.api.call(action.service, { id: item.id })
    message.value = `${action.label}: ${item.title} · ${t('pu.done')}`
  } catch (e) {
    message.value = why(e)
  } finally {
    acting.value = ''
  }
}
</script>
<template>
  <section class="plugin-search">
    <h2>{{ definition.label }}</h2>
    <form class="bar" role="search" @submit.prevent="search">
      <input v-model="query" class="input" type="search" maxlength="256" autocomplete="off" :aria-label="definition.label" :disabled="busy" />
      <button class="btn btn-primary" :disabled="busy">{{ busy ? t('pu.searching') : t('pu.search') }}</button>
    </form>
    <p class="status" role="status">{{ message }}</p>
    <p v-if="items && !items.length" class="none">{{ t('pu.no_results') }}</p>
    <ul v-else-if="items" class="results">
      <li v-for="item in items" :key="item.id" class="result">
        <div class="what">
          <span class="title">{{ item.title }}</span>
          <span v-if="item.subtitle" class="subtitle">{{ item.subtitle }}</span>
          <span v-if="item.detail" class="detail">{{ item.detail }}</span>
        </div>
        <div v-if="definition.actions.length" class="actions">
          <button
            v-for="(action, i) in definition.actions"
            :key="action.service"
            type="button"
            class="btn btn-small"
            :class="{ 'btn-primary': i === definition.actions.length - 1 }"
            :disabled="!!acting"
            @click="act(item, action)"
          >{{ action.label }}</button>
        </div>
      </li>
    </ul>
  </section>
</template>
<style scoped>
.plugin-search { display: grid; gap: 12px; padding: 20px; max-width: 880px; }
.bar { display: flex; gap: 8px; }
.bar .input { flex: 1; min-width: 0; }
.status:empty { display: none; }
.status, .none { color: var(--ink-muted); }
.results { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
.result { display: flex; gap: 12px; align-items: center; justify-content: space-between; padding: 10px 12px; border-radius: var(--radius-s); background: var(--surface-2); }
.what { display: grid; gap: 2px; min-width: 0; }
.title { font-weight: 600; overflow-wrap: anywhere; }
.subtitle { color: var(--ink-muted); font-size: var(--t-s); }
.detail { color: var(--ink-muted); font-size: var(--t-s); overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
.actions { display: flex; gap: 6px; flex-shrink: 0; }
@media (max-width: 560px) { .result { flex-direction: column; align-items: stretch; } .actions { justify-content: flex-end; } }
</style>
