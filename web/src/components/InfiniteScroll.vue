<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'

const props = defineProps<{ cursor: string | null; busy?: boolean }>()
const emit = defineEmits<{ load: [] }>()
const end = ref<HTMLElement | null>(null)
let observer: IntersectionObserver | undefined
function observe() {
  observer?.disconnect()
  if (end.value && !props.busy) observer?.observe(end.value)
}
onMounted(() => {
  if (typeof IntersectionObserver === 'undefined') return
  observer = new IntersectionObserver(entries => {
    if (entries.some(entry => entry.isIntersecting) && !props.busy) {
      observer?.disconnect()
      emit('load')
    }
  }, { rootMargin: '200px' })
  observe()
})
watch(() => [props.cursor, props.busy], observe, { flush: 'post' })
onBeforeUnmount(() => observer?.disconnect())
</script>

<template><div ref="end" class="scroll-end" aria-hidden="true" /></template>

<style scoped>
.scroll-end { height: 1px; width: 100%; }
</style>
