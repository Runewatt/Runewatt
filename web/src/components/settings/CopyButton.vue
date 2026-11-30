<script setup lang="ts">
import { ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { t } from '@/i18n'

const props = withDefaults(defineProps<{ text: string; label?: string; small?: boolean; primary?: boolean }>(), { label: undefined })
const copied = ref(false)
let timer: ReturnType<typeof setTimeout> | undefined

async function copy() {
  try {
    await navigator.clipboard.writeText(props.text)
  } catch {
    // Clipboard API can be unavailable (insecure origin); fall back to a hidden textarea.
    const ta = document.createElement('textarea')
    ta.value = props.text
    ta.setAttribute('readonly', '')
    ta.style.position = 'fixed'
    ta.style.opacity = '0'
    document.body.appendChild(ta)
    ta.select()
    try {
      document.execCommand('copy')
    } finally {
      ta.remove()
    }
  }
  copied.value = true
  clearTimeout(timer)
  timer = setTimeout(() => (copied.value = false), 1800)
}
</script>

<template>
  <button type="button" class="btn copy" :class="{ 'btn-small': small, 'btn-primary': primary, done: copied }" @click="copy">
    <Icon :name="copied ? 'check' : 'copy'" :size="small ? 16 : 18" />
    <span aria-live="polite">{{ copied ? t('gen.copied') : (label ?? t('dr.copy')) }}</span>
  </button>
</template>

<style scoped>
.copy.done:not(.btn-primary) {
  background: var(--on-soft);
  color: var(--ink);
}
</style>
