<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId, watch } from 'vue'
import Icon from './Icon.vue'
import Sheet from './Sheet.vue'
import { loadCatalogs, sets } from '@/icons/catalog'
import { useIconSets } from '@/stores/iconSets'
import { useAccounts } from '@/stores/accounts'
import { useHass } from '@/stores/hass'
import { locale, t } from '@/i18n'

const props = withDefaults(defineProps<{ modelValue?: string | null; label?: string; disabled?: boolean; /** Only the icon, as a square button. */ compact?: boolean }>(), { label: undefined })
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()
const store = useIconSets()
const accounts = useAccounts()
const hass = useHass()
const titleId = useId()
const open = ref(false)
const query = ref('')
const namespace = ref('mdi')
const importing = ref(false)
const importNamespace = ref('')
const error = ref('')
const busy = ref(false)
const loading = ref(false)
const grid = ref<HTMLElement | null>(null)
const scroll = ref(0)
const columns = ref(6)
const height = ref(360)
let resize: ResizeObserver | undefined
const canImport = computed(() => store.supported && (hass.mode === 'demo' || accounts.me?.is_admin))
const catalog = computed(sets)
const matches = computed(() => {
  const terms = query.value.toLowerCase().trim().split(/\s+/).filter(Boolean)
  return catalog.value.filter(s => !namespace.value || s.namespace === namespace.value).flatMap(s => Object.entries(s.icons).map(([name, glyph]) => ({
    id: `${s.namespace}:${name}`, name: name.replaceAll('-', ' '), search: `${s.namespace}:${name} ${glyph.keywords?.join(' ') ?? ''}`.toLowerCase().replaceAll('-', ' '),
  }))).filter(icon => terms.every(term => icon.search.includes(term.replaceAll('-', ' '))))
})
const rowHeight = 72
const rows = computed(() => Math.ceil(matches.value.length / columns.value))
const firstRow = computed(() => Math.max(0, Math.floor(scroll.value / rowHeight) - 2))
const endRow = computed(() => Math.min(rows.value, firstRow.value + Math.ceil(height.value / rowHeight) + 4))
const visible = computed(() => matches.value.slice(firstRow.value * columns.value, endRow.value * columns.value))
watch([query, namespace], () => { scroll.value = 0; if (grid.value) grid.value.scrollTop = 0 })
watch(grid, el => {
  resize?.disconnect()
  if (!el) return
  const measure = () => { columns.value = Math.max(3, Math.floor(el.clientWidth / 76)); height.value = el.clientHeight }
  measure()
  if (typeof ResizeObserver !== 'undefined') { resize = new ResizeObserver(measure); resize.observe(el) }
})
onBeforeUnmount(() => resize?.disconnect())
async function show() {
  open.value = true; error.value = ''; query.value = ''; scroll.value = 0
  namespace.value = props.modelValue?.split(':')[0] || 'mdi'
  if (!catalog.value.some(s => s.namespace === namespace.value)) namespace.value = 'mdi'
  loading.value = true
  try { await Promise.all([loadCatalogs(), store.refresh()]) }
  catch { error.value = t('ip.load_failed') }
  finally { loading.value = false }
}
function choose(id: string) { emit('update:modelValue', id); open.value = false }
async function keys(event: KeyboardEvent) {
  const index = Number((event.target as HTMLElement).closest('[data-index]')?.getAttribute('data-index'))
  if (!Number.isFinite(index)) return
  const delta: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: columns.value, ArrowUp: -columns.value }
  if (!(event.key in delta)) return
  event.preventDefault()
  const next = Math.max(0, Math.min(matches.value.length - 1, index + delta[event.key]!))
  const top = Math.floor(next / columns.value) * rowHeight
  if (grid.value && (top < grid.value.scrollTop || top + rowHeight > grid.value.scrollTop + height.value)) { grid.value.scrollTop = top; scroll.value = top }
  await nextTick()
  grid.value?.querySelector<HTMLElement>(`[data-index="${next}"]`)?.focus()
}
async function upload(event: Event) {
  const input = event.target as HTMLInputElement
  const file = input.files?.[0]
  if (!file) return
  // One upload at a time; the spinner by the file field shows it's on its way.
  if (busy.value) { input.value = ''; return }
  busy.value = true; error.value = ''
  try {
    if (file.size > 500_000) throw Error(t('ip.too_big'))
    const value = JSON.parse(await file.text())
    if (importNamespace.value.trim()) value.namespace = importNamespace.value.trim()
    namespace.value = await store.upload(value)
    importing.value = false; query.value = ''
  } catch (e) { error.value = e instanceof Error ? e.message : String(e) }
  finally { busy.value = false; input.value = '' }
}
/** "mdi:door-open" reads as "Door open". */
const iconLabel = (name: string) => {
  const s = (name.split(':').pop() ?? name).replace(/[-_]+/g, ' ')
  return s.charAt(0).toUpperCase() + s.slice(1)
}
function sample() {
  const data = { namespace: 'garden', name: 'Garden', icons: { leaf: { path: 'M4 20C4 8 12 4 20 4C20 12 16 20 4 20Z', keywords: ['plant', 'outdoors'] } } }
  const url = URL.createObjectURL(new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' }))
  const a = document.createElement('a'); a.href = url; a.download = 'garden-icons.json'; a.click(); URL.revokeObjectURL(url)
}
</script>

<template>
  <button type="button" class="icon-choice input" :class="{ compact }" :disabled="disabled" :aria-label="label ?? t('ip.choose')" :title="compact ? (modelValue ? iconLabel(modelValue) : t('ip.choose')) : undefined" aria-haspopup="dialog" @click="show">
    <Icon :name="modelValue || 'mdi:shape-outline'" :size="24" /><template v-if="!compact"><span :title="modelValue || undefined">{{ modelValue ? iconLabel(modelValue) : t('ip.choose') }}</span><Icon name="chevron" :size="14" /></template>
  </button>
  <Sheet :open="open" :labelledby="titleId" width="620px" @close="open = false">
    <div class="picker">
      <div class="sheet-header"><h2 :id="titleId">{{ t('ip.choose') }}</h2><button type="button" class="icon-btn" :aria-label="t('ip.close')" @click="open = false"><Icon name="close" /></button></div>
      <input v-model="query" class="input search" type="search" :aria-label="t('ip.search')" :placeholder="t('ip.search_ph')" autocomplete="off" data-1p-ignore data-autofocus />
      <div class="set-tabs" role="group" :aria-label="t('ip.sets')"><button v-for="s in catalog" :key="s.namespace" type="button" :aria-pressed="namespace === s.namespace" @click="namespace = s.namespace">{{ s.name }} <small>{{ s.namespace }}:</small></button></div>
      <p class="meta" role="status">{{ loading ? t('ip.loading') : t('ip.count', { count: matches.length, n: matches.length.toLocaleString(locale) }) }}</p>
      <div ref="grid" class="icon-grid" role="group" :aria-label="t('ip.icons')" @scroll="scroll = ($event.target as HTMLElement).scrollTop" @keydown="keys">
        <div :style="{ height: `${rows * rowHeight}px`, position: 'relative' }">
          <div class="visible-icons" :style="{ gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`, top: `${firstRow * rowHeight}px` }">
            <button v-for="(icon, i) in visible" :key="icon.id" type="button" :data-index="firstRow * columns + i" :aria-label="icon.id" :aria-pressed="modelValue === icon.id" :title="icon.id" @click="choose(icon.id)"><Icon :name="icon.id" :size="28" /><span>{{ icon.name }}</span></button>
          </div>
        </div>
        <p v-if="!loading && !matches.length" class="empty">{{ t('ip.none') }}</p>
      </div>
      <p v-if="error" class="error" role="alert">{{ error }}</p>
      <footer><button type="button" class="btn btn-ghost" @click="choose('')">{{ t('ip.default') }}</button><button v-if="canImport" type="button" class="btn" :aria-expanded="importing" @click="importing = !importing">{{ t('ip.upload') }}</button></footer>
      <section v-if="importing && canImport" class="import">
        <h3>{{ t('ip.share_h') }}</h3><p>{{ t('ip.share_p') }}</p>
        <label class="field"><span>{{ t('ip.namespace') }}</span><input v-model="importNamespace" class="input" :placeholder="t('ip.namespace_ph')" maxlength="48" spellcheck="false" /></label>
        <p>{{ t('ip.format') }}</p>
        <button type="button" class="btn btn-small" @click="sample">{{ t('ip.example') }}</button>
        <label class="field"><span>{{ t('ip.choose_file') }} <span class="busy-spinner" :class="{ on: busy }" aria-hidden="true" /></span><input type="file" accept=".json,application/json" :aria-busy="busy || undefined" @change="upload" /></label>
      </section>
    </div>
  </Sheet>
</template>

<style scoped>
.icon-choice { display: flex; gap: 10px; align-items: center; text-align: left; min-width: 0; }
.icon-choice span { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.icon-choice.compact { width: 48px; height: 48px; padding: 0; justify-content: center; flex: none; }
.picker { padding: 20px; display: grid; gap: 12px; min-width: 0; }
.sheet-header, footer { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
h2, h3, p { margin: 0; }
.set-tabs { display: flex; gap: 6px; overflow-x: auto; padding: 2px; }
.set-tabs button { padding: 7px 10px; border-radius: var(--radius-s); white-space: nowrap; border: 1px solid var(--control-line); }
.set-tabs button[aria-pressed='true'] { background: var(--selection); color: var(--selection-ink); border-color: var(--selection); }
small { opacity: .85; }
.meta, .import p { font-size: var(--t-s); color: var(--ink-muted); }
.icon-grid { height: min(50vh, 432px); min-height: 216px; overflow: auto; overscroll-behavior: contain; scrollbar-gutter: stable; border: 1px solid var(--line); border-radius: var(--radius-s); }
.visible-icons { display: grid; position: absolute; left: 0; right: 0; grid-auto-rows: 72px; }
.visible-icons button { display: flex; flex-direction: column; justify-content: center; align-items: center; gap: 4px; min-width: 0; border: 2px solid transparent; border-radius: var(--radius-s); }
.visible-icons button:hover { background: var(--surface-2); }
.visible-icons button[aria-pressed='true'] { border-color: var(--selection); background: var(--selection-soft); }
.visible-icons span { font-size: 10px; width: 100%; padding: 0 3px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.empty { padding: 20px; }
.error { color: var(--danger); }
.import { display: grid; gap: 10px; padding-top: 16px; border-top: 1px solid var(--line); }
.import .btn { justify-self: start; }
@media (max-width: 480px) { .picker { padding: 14px; } h2 { font-size: var(--t-xl); } }
</style>
