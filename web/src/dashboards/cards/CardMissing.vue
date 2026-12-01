<script setup lang="ts">
import Icon from '@/components/Icon.vue'
import { t } from '@/i18n'
defineProps<{ entity?: string; message?: string }>()
</script>

<template>
  <div class="dcard dcard-missing">
    <Icon name="alert" :size="22" style="margin: 0 auto" />
    <span>{{ message ?? (entity ? t('cm.unavailable', { name: entity }) : t('cm.device_unavailable')) }}</span>
  </div>
</template>

<style src="./card.css"></style>
