<script setup lang="ts">
// Markdown from someone else (a notification, say), shown as text: headings, paragraphs, lists,
// quotes and bold, italic and code. No v-html, links or images.
import { computed } from 'vue'
import { parseMarkdown, type Run } from '@/dashboards/model'

const props = defineProps<{ text: string }>()
const blocks = computed(() => parseMarkdown(props.text))
const cls = (r: Run) => ({ b: r.strong, i: r.em, c: r.code })
</script>

<template>
  <div class="md">
    <template v-for="(b, bi) in blocks" :key="bi">
      <p v-if="b.kind === 'h'" :class="['h', `h${b.level}`]"><span v-for="(r, i) in b.runs" :key="i" :class="cls(r)">{{ r.text }}</span></p>
      <p v-else-if="b.kind === 'p'"><span v-for="(r, i) in b.runs" :key="i" :class="cls(r)">{{ r.text }}</span></p>
      <blockquote v-else-if="b.kind === 'quote'"><span v-for="(r, i) in b.runs" :key="i" :class="cls(r)">{{ r.text }}</span></blockquote>
      <hr v-else-if="b.kind === 'hr'" />
      <component :is="b.kind" v-else>
        <li v-for="(item, ii) in b.items" :key="ii"><span v-for="(r, i) in item" :key="i" :class="cls(r)">{{ r.text }}</span></li>
      </component>
    </template>
  </div>
</template>

<style scoped>
.md {
  display: grid;
  gap: 6px;
  line-height: 1.45;
  overflow-wrap: anywhere;
}
.md > * {
  margin: 0;
}
.h {
  font-weight: calc(var(--weight-label) + 50);
}
.h1 {
  font-size: var(--t-l);
}
ul,
ol {
  padding-left: 1.3em;
  display: grid;
  gap: 2px;
}
ul {
  list-style: disc;
}
ol {
  list-style: decimal;
}
blockquote {
  border-left: 3px solid var(--accent);
  padding-left: 10px;
  color: var(--ink-muted);
}
hr {
  border: 0;
  border-top: 1px solid var(--line);
}
.b {
  font-weight: 750;
}
.i {
  font-style: italic;
}
.c {
  font-family: ui-monospace, 'Cascadia Code', monospace;
  font-size: 0.92em;
  padding: 1px 5px;
  border-radius: 5px;
  background: var(--surface-2);
}
</style>
