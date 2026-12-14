<script setup lang="ts" generic="T">
// A long list drawn a screenful at a time: rows of one height, only those near the visible part
// of the page in the DOM. It scrolls with the page (whatever element scrolls it), so it can sit in
// a card among other content.
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'

const props = withDefaults(
  defineProps<{
    items: T[]
    /** Each row's height, in px. */
    rowHeight: number
    keyOf: (item: T, index: number) => string | number
    /** Rows drawn beyond each edge of the screen. */
    overscan?: number
    /** ARIA role for each row (the list's own role comes from its attributes). */
    rowRole?: string
  }>(),
  { overscan: 8, rowRole: undefined },
)
defineSlots<{ default(p: { item: T; index: number }): unknown }>()

const root = ref<HTMLElement | null>(null)
const first = ref(0)
const last = ref(0)

function measure() {
  const el = root.value
  const n = props.items.length
  if (!el || !n) {
    first.value = 0
    last.value = 0
    return
  }
  const top = el.getBoundingClientRect().top
  const view = window.innerHeight || 800
  const h = props.rowHeight
  // Rows whose band [top + i*h, top + (i+1)*h) meets [0, view).
  const from = Math.floor(-top / h)
  const to = Math.ceil((view - top) / h)
  first.value = Math.max(0, Math.min(n, from - props.overscan))
  last.value = Math.max(first.value, Math.min(n, to + props.overscan))
}

let frame = 0
function soon() {
  if (frame) return
  frame = requestAnimationFrame(() => {
    frame = 0
    measure()
  })
}

onMounted(() => {
  measure()
  window.addEventListener('scroll', soon, { capture: true, passive: true })
  window.addEventListener('resize', soon, { passive: true })
})
onBeforeUnmount(() => {
  window.removeEventListener('scroll', soon, { capture: true })
  window.removeEventListener('resize', soon)
  if (frame) cancelAnimationFrame(frame)
})
watch(
  () => [props.items.length, props.rowHeight],
  () => measure(),
  { flush: 'post' },
)

const shown = computed(() => props.items.slice(first.value, last.value).map((item, i) => ({ item, index: first.value + i })))

defineExpose({
  /** Scroll so row `index` is on screen. */
  reveal(index: number) {
    const el = root.value
    if (!el) return
    const top = el.getBoundingClientRect().top + index * props.rowHeight
    if (top < 0 || top + props.rowHeight > window.innerHeight) {
      const row = el.querySelector<HTMLElement>(`[data-index="${index}"]`)
      if (row) row.scrollIntoView({ block: 'nearest' })
      else el.scrollIntoView?.({ block: 'start' })
    }
  },
})
</script>

<template>
  <div ref="root" class="vlist" :style="{ height: `${items.length * rowHeight}px` }">
    <div
      v-for="r in shown"
      :key="keyOf(r.item, r.index)"
      class="vrow"
      :role="rowRole"
      :data-index="r.index"
      :style="{ transform: `translateY(${r.index * rowHeight}px)`, height: `${rowHeight}px` }"
    >
      <slot :item="r.item" :index="r.index" />
    </div>
  </div>
</template>

<style scoped>
.vlist {
  position: relative;
  contain: layout;
}
.vrow {
  position: absolute;
  inset-inline: 0;
  top: 0;
}
</style>
