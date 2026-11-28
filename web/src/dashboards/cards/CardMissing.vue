<script setup lang="ts">
import Icon from '@/components/Icon.vue'
defineProps<{ entity?: string; message?: string }>()
</script>

<template>
  <div class="dcard dcard-missing">
    <Icon name="alert" :size="22" style="margin: 0 auto" />
    <span>{{ message ?? `${entity ?? 'This device'} isn’t available` }}</span>
  </div>
</template>

<style src="./card.css"></style>
