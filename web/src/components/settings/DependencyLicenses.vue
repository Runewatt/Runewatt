<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { t } from '@/i18n'

interface Package { id: string; name: string; version: string; license: string; url: string; texts: number[]; groups: string[] }
const inventory = ref<{ packages: Package[]; texts: string[] } | null>(null)
const failed = ref(false)
const query = ref('')
const group = ref('all')
const expanded = ref(new Set<string>())
const groups = computed(() => [
  { id: 'all', label: t('ab.dep_all') }, { id: 'server', label: t('ab.dep_server') },
  { id: 'web', label: t('ab.dep_web') }, { id: 'plugins', label: t('ab.dep_plugins') }, { id: 'data', label: t('ab.dep_data') },
])
const filtered = computed(() => {
  const terms = query.value.toLowerCase().trim().split(/\s+/).filter(Boolean)
  return (inventory.value?.packages ?? []).filter(p =>
    (group.value === 'all' || p.groups.includes(group.value)) &&
    terms.every(term => `${p.name} ${p.version} ${p.license}`.toLowerCase().includes(term)))
})
// The complete inventory is local: lay out every compact row so scroll height stays stable.
// License bodies remain lazy until opened.
watch([query, group], () => { expanded.value.clear() })
function safeUrl(url: string) { return /^https?:\/\//i.test(url) ? url : undefined }
function references(license: string) {
  if (license === 'Public domain') return [{ name: license, url: 'https://www.naturalearthdata.com/about/terms-of-use/' }]
  if (license === 'Not declared') return []
  return [...new Set(license.match(/[A-Za-z0-9][A-Za-z0-9.+-]*/g) ?? [])]
    .filter(name => !['AND', 'OR', 'WITH'].includes(name) && !name.startsWith('LicenseRef-'))
    .map(name => ({ name, url: `https://spdx.org/licenses/${encodeURIComponent(name)}.html` }))
}
function toggle(id: string, event: Event) {
  if ((event.target as HTMLDetailsElement).open) expanded.value.add(id)
  else expanded.value.delete(id)
}
async function load() {
  failed.value = false
  try { inventory.value = (await import('@/generated/licenses.json')).default }
  catch { failed.value = true }
}
onMounted(load)
</script>

<template>
  <section class="dependencies" aria-labelledby="dependencies-title">
    <header>
      <h2 id="dependencies-title">{{ t('ab.dependencies') }}</h2>
      <p class="hint">{{ t('ab.dep_hint') }}</p>
    </header>
    <div v-if="failed" role="alert"><p>{{ t('ab.dep_failed') }}</p><button type="button" class="btn" @click="load">{{ t('ab.dep_retry') }}</button></div>
    <p v-else-if="!inventory" role="status">{{ t('ab.dep_loading') }}</p>
    <template v-else>
      <div class="filters">
        <label class="field"><span>{{ t('ab.dep_search') }}</span><input v-model="query" type="search" class="input" autocomplete="off" data-1p-ignore :placeholder="t('ab.dep_placeholder')" /></label>
        <label class="field"><span>{{ t('ab.dep_group') }}</span><select v-model="group" class="input"><option v-for="g in groups" :key="g.id" :value="g.id">{{ g.label }}</option></select></label>
      </div>
      <p class="hint" role="status">{{ t('ab.dep_count', { count: filtered.length, total: inventory.packages.length }) }}</p>
      <ul class="packages">
        <li v-for="p in filtered" :key="p.id" class="package" data-testid="dependency">
          <details @toggle="toggle(p.id, $event)">
            <summary>
              <span class="package-heading"><strong>{{ p.name }}</strong><span class="version">{{ p.version }}</span></span>
              <span class="license" :title="t('ab.dep_license')">{{ p.license }}</span>
            </summary>
            <div v-if="expanded.has(p.id)" class="license-body">
              <span class="origin">{{ p.groups.map(id => groups.find(g => g.id === id)?.label).join(' · ') }}</span>
              <div class="references"><a v-if="safeUrl(p.url)" class="homepage" :href="safeUrl(p.url)" target="_blank" rel="noopener noreferrer">{{ p.name }} ↗</a><a v-for="r in references(p.license)" :key="r.name" :href="r.url" target="_blank" rel="noopener noreferrer">{{ r.name }} ↗</a></div>
              <pre v-for="id in p.texts" :key="id">{{ inventory.texts[id] }}</pre>
              <p v-if="!p.texts.length" class="hint">{{ t('ab.dep_no_text') }}</p>
            </div>
          </details>
        </li>
      </ul>
      <p v-if="!filtered.length">{{ t('ab.dep_empty') }}</p>
    </template>
  </section>
</template>

<style scoped>
.dependencies { display: grid; gap: 10px; min-width: 0; padding-top: 20px; border-top: 1px solid var(--line); }
header { display: grid; gap: 8px; }
h2, p { margin: 0; }
.hint { color: var(--ink-muted); font-size: var(--t-s); }
.filters { display: grid; grid-template-columns: minmax(0, 1fr) minmax(160px, .45fr); gap: 12px; }
.packages { list-style: none; margin: 0; padding: 0; border-top: 1px solid var(--line); }
.package { padding: 0; border-bottom: 1px solid var(--line); min-width: 0; }
.package-heading { display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px 12px; overflow-wrap: anywhere; }
.package-heading a { color: var(--ink); font-weight: var(--weight-strong); text-decoration: underline; text-decoration-color: var(--control-line); text-underline-offset: .2em; }
.package-heading a:hover { color: var(--link); }
.version { font-variant-numeric: tabular-nums; color: var(--ink-muted); }
.origin { display: block; margin: 2px 0 6px; color: var(--ink-muted); font-size: var(--t-xs); }
summary { cursor: pointer; display: grid; grid-template-columns: 12px minmax(0, 1fr) minmax(100px, .7fr); align-items: baseline; gap: 8px; padding: 7px 4px; font-size: var(--t-s); list-style: none; }
summary::-webkit-details-marker { display: none; }
summary::before { content: '▸'; color: var(--ink-muted); }
details[open] > summary::before { content: '▾'; }
summary:hover { background: var(--surface-2); }
.license { color: var(--link); overflow-wrap: break-word; text-align: right; }

.license-body { display: grid; gap: 12px; padding: 8px 0; }
.references { display: flex; flex-wrap: wrap; gap: 8px 16px; }
.references a { text-decoration: underline; }
pre { margin: 0; padding: 16px; max-height: 320px; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; background: var(--surface-2); color: var(--ink); border: 1px solid var(--line); border-radius: var(--radius-s); font-size: var(--t-xs); }

@media (max-width: 520px) { .filters { grid-template-columns: minmax(0, 1fr); } summary { grid-template-columns: 10px minmax(0, 1fr) minmax(85px, .6fr); gap: 6px; } }
</style>
