import { onBeforeUnmount, onMounted, ref } from 'vue'

/** A reactive "now" in ms that ticks at the given interval (for relative times and media progress). */
export function useNow(intervalMs = 1000) {
  const now = ref(Date.now())
  let t: ReturnType<typeof setInterval> | null = null
  onMounted(() => (t = setInterval(() => (now.value = Date.now()), intervalMs)))
  onBeforeUnmount(() => t && clearInterval(t))
  return now
}
