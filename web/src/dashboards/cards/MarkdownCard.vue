<script setup lang="ts">
import { computed } from 'vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { MAX_MARKDOWN_LEN, parseMarkdown, renderTemplate, type Run } from '../model'

// Live values are filled in first, then the result is split into blocks and runs. Everything
// is rendered as text nodes: no v-html, no links, no images.
const props = defineProps<{ card: Card }>()
const hass = useHass()
const blocks = computed(() => parseMarkdown(renderTemplate(props.card.options?.text ?? '', hass.entities, MAX_MARKDOWN_LEN)))
const cls = (r: Run) => ({ b: r.strong, i: r.em, c: r.code })
</script>

<template>
  <div class="dcard md">
    <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
    <div class="body">
      <template v-for="(b, bi) in blocks" :key="bi">
        <component :is="`h${b.level + 2}`" v-if="b.kind === 'h'" :class="`h${b.level}`">
          <span v-for="(r, i) in b.runs" :key="i" :class="cls(r)">{{ r.text }}</span>
        </component>
        <p v-else-if="b.kind === 'p'"><span v-for="(r, i) in b.runs" :key="i" :class="cls(r)">{{ r.text }}</span></p>
        <blockquote v-else-if="b.kind === 'quote'"><span v-for="(r, i) in b.runs" :key="i" :class="cls(r)">{{ r.text }}</span></blockquote>
        <hr v-else-if="b.kind === 'hr'" />
        <component :is="b.kind" v-else>
          <li v-for="(item, ii) in b.items" :key="ii"><span v-for="(r, i) in item" :key="i" :class="cls(r)">{{ r.text }}</span></li>
        </component>
      </template>
    </div>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.body {
  display: grid;
  gap: 8px;
  align-content: start;
  font-size: var(--t-s);
  line-height: 1.5;
  overflow: auto;
}
.body > * {
  margin: 0;
}
.h1,
.h2,
.h3 {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  letter-spacing: var(--tracking, 0);
  line-height: 1.2;
}
.h1 {
  font-size: var(--t-xl);
}
.h2 {
  font-size: var(--t-l);
}
.h3 {
  font-size: var(--t-m);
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
  border: none;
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
