<script setup lang="ts">
import { computed } from 'vue'
import { deref, refName, typeLabel, type OpenApiDoc, type Schema } from '@/dev/openapi'
import { t } from '@/i18n'

defineOptions({ name: 'SchemaTree' })
const props = withDefaults(defineProps<{ doc: OpenApiDoc; schema?: Schema; depth?: number; seen?: string[] }>(), { depth: 0, seen: () => [] })

const resolved = computed(() => deref(props.doc, props.schema))
const name = computed(() => refName(props.schema))
// Stop on reference cycles and past a sane depth.
const cyclic = computed(() => !!name.value && props.seen.includes(name.value))
const nextSeen = computed(() => (name.value ? [...props.seen, name.value] : props.seen))
const target = computed(() => {
  const r = resolved.value
  if (!r) return undefined
  const t = Array.isArray(r.type) ? r.type : [r.type]
  if (t.includes('array')) return deref(props.doc, r.items)
  return r
})
const props_ = computed(() => Object.entries(target.value?.properties ?? {}))
const required = computed(() => new Set(target.value?.required ?? []))
</script>

<template>
  <div class="tree">
    <p v-if="!depth" class="root"><code>{{ typeLabel(doc, schema) }}</code><span v-if="resolved?.description" class="desc">{{ resolved.description }}</span></p>
    <ul v-if="props_.length && !cyclic && depth < 4">
      <li v-for="[k, s] in props_" :key="k">
        <div class="prop">
          <code class="k">{{ k }}</code>
          <span class="t">{{ typeLabel(doc, s) }}</span>
          <span v-if="required.has(k)" class="req">{{ t('dx.required') }}</span>
          <span v-if="deref(doc, s)?.description" class="desc">{{ deref(doc, s)?.description }}</span>
        </div>
        <SchemaTree v-if="refName(s) || deref(doc, s)?.properties || deref(doc, s)?.items" :doc="doc" :schema="s" :depth="depth + 1" :seen="nextSeen" />
      </li>
    </ul>
  </div>
</template>

<style scoped>
.tree {
  font-size: var(--t-s);
}
.root {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: baseline;
  margin-bottom: 6px;
}
ul {
  list-style: none;
  margin: 0;
  padding: 0 0 0 14px;
  border-left: 1.5px solid var(--line);
  display: grid;
  gap: 4px;
}
.prop {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 6px 10px;
}
code {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: 0.92em;
}
.k {
  font-weight: var(--weight-strong);
  color: var(--ink);
}
.t {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: 0.85em;
  color: color-mix(in oklab, var(--accent) 70%, var(--ink));
}
.req {
  font-size: var(--t-xs);
  color: var(--danger);
  font-weight: var(--weight-strong);
}
.desc {
  color: var(--ink-muted);
}
</style>
