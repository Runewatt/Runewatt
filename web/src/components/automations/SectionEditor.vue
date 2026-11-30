<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import BlockCard from './BlockCard.vue'
import type { Block, Problem } from '@/automations/types'
import { kindsFor, move, problemsUnder, type NameOf, type Section } from '@/automations/model'

// `title` and `empty` replace the section's own words (a script's steps aren't "Then").
const props = defineProps<{ section: Section; blocks: Block[]; problems: Problem[]; name: NameOf; title?: string; empty?: string }>()
const emit = defineEmits<{ update: [Block[]] }>()

const TITLES: Record<Section, { title: string; empty: string; add: string }> = {
  triggers: { title: 'When', empty: 'Nothing starts it yet. Add a trigger, or run it by hand.', add: 'Add a trigger' },
  conditions: { title: 'And if', empty: 'No conditions: it runs every time it is triggered.', add: 'Add a condition' },
  actions: { title: 'Then', empty: 'It does nothing yet. Add what it should do.', add: 'Add an action' },
}
const t = computed(() => ({ ...TITLES[props.section], ...(props.title ? { title: props.title } : {}), ...(props.empty ? { empty: props.empty } : {}) }))
const adding = ref(false)
const newKinds = computed(() => kindsFor(props.section).flatMap((k) => (k.news ? [k.news] : [])))
const fresh = ref<number | null>(null)

function add(kind: string) {
  const s = kindsFor(props.section).find((k) => k.kind === kind)
  if (!s) return
  fresh.value = props.blocks.length
  emit('update', [...props.blocks, s.blank()])
  adding.value = false
}
const update = (i: number, b: Block) => emit('update', props.blocks.map((x, j) => (j === i ? b : x)))
const remove = (i: number) => emit('update', props.blocks.filter((_, j) => j !== i))
// Keys follow blocks as they move, so open cards stay open.
const keys = ref<number[]>([])
let nextKey = 0
watch(
  () => props.blocks.length,
  (n) => {
    while (keys.value.length < n) keys.value.push(nextKey++)
    if (keys.value.length > n) keys.value.length = n
  },
  { immediate: true },
)
const keyed = computed(() => props.blocks.map((b, i) => ({ b, i, key: keys.value[i] ?? -1 - i })))
function shift(i: number, d: number) {
  keys.value = move(keys.value, i, i + d)
  emit('update', move(props.blocks, i, i + d))
}
function drop(i: number) {
  keys.value.splice(i, 1)
  remove(i)
}
</script>

<template>
  <section class="section" :aria-labelledby="`sec-${section}`">
    <header class="head">
      <h2 :id="`sec-${section}`">{{ t.title }}</h2>
      <span v-if="blocks.length" class="n">{{ blocks.length }}</span>
    </header>
    <ol v-if="blocks.length" class="list">
      <BlockCard
        v-for="k in keyed"
        :key="k.key"
        :section="section"
        :block="k.b"
        :index="k.i"
        :count="blocks.length"
        :problems="problemsUnder(problems, `/${section}/${k.i}`)"
        :name="name"
        :start-open="fresh === k.i"
        @update="update(k.i, $event)"
        @remove="drop(k.i)"
        @move="shift(k.i, $event)"
      />
    </ol>
    <p v-else class="empty">{{ t.empty }}</p>
    <div class="add">
      <button type="button" class="btn btn-small" :aria-expanded="adding" @click="adding = !adding"><Icon name="plus" :size="16" />{{ t.add }}</button><NewPip v-if="!adding" :ids="newKinds" />
      <ul v-if="adding" class="menu" role="list">
        <li v-for="k in kindsFor(section)" :key="k.kind">
          <button type="button" class="opt" @click="add(k.kind)"><Icon :name="k.icon" :size="16" />{{ k.label }}</button><NewPip v-if="k.news" :id="k.news" />
        </li>
      </ul>
    </div>
  </section>
</template>

<style scoped>
.section {
  display: grid;
  gap: 10px;
}
.head {
  display: flex;
  align-items: baseline;
  gap: 10px;
}
.head h2 {
  font-size: var(--t-xl);
  font-stretch: 85%;
}
.n {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-weight: 700;
}
.list {
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
}
.empty {
  color: var(--ink-muted);
  font-size: var(--t-s);
  padding: 14px 16px;
  border-radius: var(--radius-m);
  border: 1.5px dashed var(--line);
}
.add {
  display: grid;
  gap: 8px;
  justify-items: start;
}
.menu {
  list-style: none;
  margin: 0;
  padding: 6px;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(210px, 1fr));
  gap: 4px;
  width: 100%;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
  box-shadow: var(--elev-2);
}
.opt {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 9px 12px;
  border-radius: var(--radius-s);
  font-weight: 700;
  font-size: var(--t-s);
  text-align: left;
}
.opt:hover,
.opt:focus-visible {
  background: var(--surface-2);
}
</style>
