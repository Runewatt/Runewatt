<script setup lang="ts">
import Icon from './Icon.vue'
import { useToasts } from '@/stores/toasts'
import { t as tr } from '@/i18n'

const toasts = useToasts()
</script>

<template>
  <div class="host" role="region" :aria-label="tr('toast.region')">
    <TransitionGroup name="toast" tag="ol" class="stack" aria-live="polite">
      <li v-for="t in toasts.items" :key="t.id" class="toast" :data-kind="t.kind" :role="t.kind === 'error' ? 'alert' : 'status'">
        <Icon :name="t.kind === 'error' ? 'alert' : t.kind === 'success' ? 'check' : 'dot'" :size="18" />
        <span class="msg">{{ t.message }}</span>
        <button v-if="t.action" class="btn btn-small btn-ghost" type="button" @click="t.action.run(); toasts.dismiss(t.id)">{{ t.action.label }}</button>
        <button class="icon-btn x" type="button" :aria-label="tr('toast.dismiss')" @click="toasts.dismiss(t.id)"><Icon name="close" :size="16" /></button>
      </li>
    </TransitionGroup>
  </div>
</template>

<style scoped>
.host {
  position: fixed;
  left: 50%;
  bottom: 24px;
  translate: -50% 0;
  z-index: 200;
  pointer-events: none;
  width: min(460px, calc(100vw - 24px));
}
.stack {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
}
.toast {
  pointer-events: auto;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 8px 8px 16px;
  min-height: 52px;
  border-radius: var(--radius-m);
  background: var(--ink);
  color: var(--bg);
  font-weight: 700;
  font-size: var(--t-s);
  box-shadow: 0 12px 32px -12px color-mix(in oklab, var(--bg) 40%, black);
}
.toast[data-kind='error'] {
  background: var(--danger);
  color: #fff;
}
.msg {
  flex: 1;
}
.x {
  color: inherit;
  width: 34px;
  height: 34px;
}
.x:hover {
  background: color-mix(in oklab, currentColor 14%, transparent);
  color: inherit;
}
.toast-enter-active {
  transition:
    transform 320ms var(--ease-spring),
    opacity 200ms;
}
.toast-leave-active {
  transition:
    transform 200ms,
    opacity 200ms;
  position: absolute;
  width: 100%;
}
.toast-enter-from {
  transform: translateY(16px) scale(0.96);
  opacity: 0;
}
.toast-leave-to {
  opacity: 0;
  transform: scale(0.96);
}
.toast-move {
  transition: transform 240ms var(--ease-out);
}
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .host {
    bottom: calc(14px + env(safe-area-inset-bottom));
  }
}
</style>
