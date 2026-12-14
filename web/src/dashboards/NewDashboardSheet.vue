<script setup lang="ts">
import { ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Sheet from '@/components/Sheet.vue'
import PluginSuggestions from './PluginSuggestions.vue'
import Icon from '@/components/Icon.vue'
import type { TemplateEntry } from './types'
import { useDashboards } from './store'
import { t as tr } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ open: boolean }>()
const emit = defineEmits<{ close: []; created: [id: string] }>()
const store = useDashboards()
const title = ref('')
// One dashboard is made at a time: the pressed control shows it's working, the others wait for it.
const busy = useBusy()
const fileInput = ref<HTMLInputElement | null>(null)
watch(
  () => props.open,
  (o) => {
    if (o) {
      title.value = ''
      void store.refreshThemes()
    }
  },
)

function make(key: string, work: () => Promise<{ id: string } | null>) {
  if (busy.any.value) return
  void busy.run(key, async () => {
    const d = await work()
    if (d) emit('created', d.id)
  })
}
const tplKey = (t: TemplateEntry) => `tpl:${t.pack_id}/${t.template_id}`
function blank() {
  if (!title.value.trim()) return
  make('blank', () => store.create(title.value.trim()))
}
function fromTemplate(t: TemplateEntry) {
  make(tplKey(t), () => store.adopt(t, title.value.trim() || undefined))
}
function onFile(ev: Event) {
  const input = ev.target as HTMLInputElement
  const f = input.files?.[0]
  input.value = ''
  if (!f) return
  if (f.size > 512 * 1024) return
  make('import', async () => store.importDoc(await f.text()))
}
</script>

<template>
  <Sheet :open="open" labelledby="nd-title" width="560px" @close="emit('close')">
    <div class="sheet">
      <div class="sheet-header">
        <h2 id="nd-title">{{ tr('nav.new_dashboard') }}</h2>
        <button class="icon-btn" type="button" :aria-label="tr('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>
      <form class="blank" @submit.prevent="blank">
        <label class="field">
          <span>{{ tr('nd.name') }}</span>
          <input v-model="title" class="input" maxlength="60" :placeholder="tr('nd.placeholder')" data-autofocus />
        </label>
        <button class="btn btn-primary" type="submit" :disabled="!title.trim()" v-busy="busy.is('blank')">{{ tr('nd.create') }}</button>
      </form>
      <PluginSuggestions v-if="open" @created="emit('created', $event)" />
      <h3>{{ tr('nd.from_template') }}</h3>
      <p v-if="!store.templates.length" class="muted">
        {{ tr('nd.no_templates') }}
        <RouterLink to="/plugins?browse=theme" @click="emit('close')">{{ tr('nd.browse_packs') }}</RouterLink>
      </p>
      <ul class="tpls">
        <li v-for="t in store.templates" :key="`${t.pack_id}/${t.template_id}`">
          <button class="tpl" type="button" v-busy="busy.is(tplKey(t))" @click="fromTemplate(t)">
            <span class="tn">{{ t.title }}</span>
            <span class="tp">{{ tr('nd.from', { pack: t.pack_name }) }} · {{ tr('nd.cards', { count: t.dashboard.sections.reduce((n, s) => n + s.cards.length, 0) }) }}</span>
            <span v-if="t.actions.length" class="ta">
              {{ tr('nd.buttons_call') }}
              <span v-for="a in t.actions" :key="a.service" class="svc" :class="{ sensitive: a.sensitive }">{{ a.service }}<template v-if="a.sensitive"> {{ tr('nd.asks_first') }}</template></span>
            </span>
          </button>
        </li>
      </ul>
      <h3>{{ tr('nd.import') }}</h3>
      <p class="muted">{{ tr('nd.import_sub') }}</p>
      <input ref="fileInput" class="visually-hidden" type="file" accept="application/json,.json" @change="onFile" />
      <button class="btn btn-small" type="button" v-busy="busy.is('import')" @click="fileInput?.click()"><Icon name="upload" :size="16" /> {{ tr('nd.choose') }}</button>
    </div>
  </Sheet>
</template>

<style scoped>
.sheet {
  display: grid;
  gap: 14px;
  padding: 24px;
}
.sheet-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
h2 {
  font-size: var(--t-xl);
}
h3 {
  font-size: var(--t-m);
  margin-top: 8px;
}
.blank {
  display: grid;
  gap: 10px;
}
.muted {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.muted a {
  color: var(--accent);
  font-weight: var(--weight-strong);
}
.tpls {
  list-style: none;
  display: grid;
  gap: 8px;
}
.tpl {
  display: grid;
  gap: 4px;
  width: 100%;
  text-align: left;
  padding: 14px;
  border-radius: var(--radius-m);
  background: var(--surface-2);
  border: 1.5px solid transparent;
}
.tpl:hover {
  border-color: var(--accent);
}
.tn {
  font-weight: var(--weight-strong);
}
.tp,
.ta {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.ta {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
}
.svc {
  padding: 2px 8px;
  border-radius: var(--radius-pill);
  background: var(--surface-3);
  color: var(--ink);
  font-family: ui-monospace, monospace;
}
.svc.sensitive {
  background: var(--danger-soft);
  color: var(--danger);
}
</style>
