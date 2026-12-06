<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { useDashboards } from './store'
import { suggestDashboard } from './suggestions'
import { newId, validateDashboard } from './model'
import type { Dashboard } from './types'
import DashboardCanvas from './DashboardCanvas.vue'
import Sheet from '@/components/Sheet.vue'
const emit = defineEmits<{ created: [id: string] }>()
const hass = useHass()
const plugins = usePlugins()
const store = useDashboards()
const key = 'dashboard-suggestions-dismissed'
const dismissed = ref<string[]>(hass.kept<string[]>(key) ?? [])
const showDismissed = ref(false)
const preview = ref<{ key: string; name: string; dashboard: Dashboard } | null>(null)
const busy = ref(false)
onMounted(() => { void plugins.refresh() })
const proposals = computed(() => plugins.installed.flatMap(plugin => {
  const dashboard = suggestDashboard(plugin, hass.registry, hass.entities)
  if (!dashboard) return []
  const fingerprint = `${plugin.plugin_id}:${JSON.stringify(plugin.dashboard_suggestion)}`
  return [{ key: fingerprint, name: plugin.name, dashboard }]
}))
const visible = computed(() => proposals.value.filter(p => showDismissed.value || !dismissed.value.includes(p.key)))
function dismiss(id: string) {
  dismissed.value = [...new Set([...dismissed.value, id])].slice(-100)
  hass.keep(key, dismissed.value)
}
async function accept() {
  const p = preview.value
  if (!p || busy.value) return
  const d = { ...p.dashboard, id: newId(p.dashboard.id, store.list.map(d => d.dashboard_id)) }
  if (!validateDashboard(d).ok) return
  busy.value = true
  try {
    const saved = await store.saveNew(d)
    if (saved) { dismiss(p.key); preview.value = null; emit('created', saved.id) }
  } finally { busy.value = false }
}
</script>
<template>
  <section class="suggestions">
    <h3>Suggested by your plugins</h3>
    <p>Preview a page built from discovered devices. Nothing is added until you choose Add dashboard.</p>
    <p v-if="!visible.length">No new suggestions yet. Connect a plugin that offers a dashboard to see it here.</p>
    <article v-for="p in visible" :key="p.key">
      <div><strong>{{ p.dashboard.title }}</strong><p>{{ p.name }} · {{ p.dashboard.sections.reduce((n, s) => n + s.cards.length, 0) }} devices</p></div>
      <button class="btn btn-small" type="button" @click="preview = p">Preview</button>
      <button class="btn btn-small btn-ghost" type="button" @click="dismiss(p.key)">Dismiss</button>
    </article>
    <button v-if="dismissed.length" type="button" class="btn btn-small btn-ghost" @click="showDismissed = !showDismissed">{{ showDismissed ? 'Hide dismissed' : 'Show dismissed' }}</button>
    <Sheet :open="!!preview" labelledby="suggestion-title" width="1100px" @close="preview = null">
      <div v-if="preview" class="review">
        <header><div><h2 id="suggestion-title">{{ preview.dashboard.title }}</h2><p>Suggested by {{ preview.name }}. Preview controls are disabled.</p></div><button class="btn btn-small" type="button" @click="preview = null">Close</button></header>
        <div inert class="canvas"><DashboardCanvas :dashboard="preview.dashboard" :theme="null" preview /></div>
        <footer><p>You can edit every card after adding it. Existing dashboards stay as they are.</p><button class="btn btn-primary" type="button" :disabled="busy" @click="accept">Add dashboard</button></footer>
      </div>
    </Sheet>
  </section>
</template>
<style scoped>
.suggestions { display: grid; gap: 12px; }
p { color: var(--ink-muted); font-size: var(--t-s); }
article, header, footer { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
article { padding: 14px; border: 1px solid var(--line); border-radius: var(--radius-m); }
article > div, header > div, footer > p { flex: 1; }
.review { padding: 24px; display: grid; gap: 24px; }
.canvas { padding: 20px; border: 1px solid var(--line); border-radius: var(--radius-l); overflow: hidden; }
</style>
