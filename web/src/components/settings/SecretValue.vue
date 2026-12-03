<script setup lang="ts">
import { ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import { t } from '@/i18n'

const props = defineProps<{ value: string; label: string }>()
const revealed = ref(false)
watch(() => props.value, () => { revealed.value = false })
</script>

<template>
  <div class="secret-value">
    <code :aria-label="label">{{ revealed ? value : '••••••••••••' }}</code>
    <button type="button" class="btn btn-small btn-ghost" :aria-label="t(revealed ? 'secret.hide' : 'secret.show', { name: label })" :aria-pressed="revealed" @click="revealed = !revealed">
      <Icon :name="revealed ? 'eye-off' : 'eye'" :size="18" />
    </button>
  </div>
</template>

<style scoped>
.secret-value { display: flex; align-items: center; gap: 8px; min-width: 0; }
code { overflow-wrap: anywhere; min-width: 0; }
button { flex-shrink: 0; }
</style>
