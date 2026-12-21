<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from 'vue'
import { useAppThemeVars } from '@/themes/appVars'

const props = withDefaults(defineProps<{ open: boolean; labelledby: string; width?: string; fullscreen?: boolean }>(), { width: '460px' })
const emit = defineEmits<{ close: [] }>()
const panel = ref<HTMLElement | null>(null)
// Always the app theme (see themes/appVars.ts), whatever dashboard opened the sheet.
const appVars = useAppThemeVars()
let lastFocus: HTMLElement | null = null

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select, textarea, summary, [tabindex]:not([tabindex="-1"])'

watch(
  () => props.open,
  async (o) => {
    if (o) {
      lastFocus = document.activeElement as HTMLElement | null
      document.addEventListener('keydown', onKey)
      document.body.style.overflow = 'hidden'
      await nextTick()
      const first = panel.value?.querySelector<HTMLElement>('[data-autofocus]') ?? panel.value?.querySelector<HTMLElement>(FOCUSABLE)
      first?.focus()
    } else cleanup()
  },
  { immediate: true },
)

function cleanup() {
  document.removeEventListener('keydown', onKey)
  document.body.style.overflow = document.querySelectorAll('.sheet-root .panel').length > 1 ? 'hidden' : ''
  lastFocus?.focus?.()
  lastFocus = null
}
onBeforeUnmount(cleanup)

function onKey(e: KeyboardEvent) {
  // Nested pickers own keyboard navigation until they close.
  const panels = document.querySelectorAll('.sheet-root .panel')
  if (panels.item(panels.length - 1) !== panel.value) return
  if (e.key === 'Escape') {
    e.stopPropagation()
    emit('close')
  } else if (e.key === 'Tab' && panel.value) {
    const items = [...panel.value.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.offsetParent !== null)
    if (!items.length) return
    const first = items[0]!
    const last = items[items.length - 1]!
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault()
      last.focus()
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault()
      first.focus()
    }
  }
}
</script>

<template>
  <Teleport to="body">
    <Transition name="sheet">
      <div v-if="open" class="sheet-root" data-app-theme :style="appVars">
        <div class="scrim" @click="emit('close')"></div>
        <div ref="panel" class="panel" :class="{ 'with-footer': !!$slots.footer, fullscreen }" role="dialog" aria-modal="true" :aria-labelledby="labelledby" :style="{ '--w': width }">
          <template v-if="$slots.footer">
            <div class="sheet-content"><slot /></div>
            <div class="sheet-footer"><slot name="footer" /></div>
          </template>
          <slot v-else />
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.sheet-root {
  position: fixed;
  inset: 0;
  z-index: 120;
}
.scrim {
  position: absolute;
  inset: 0;
  background: color-mix(in oklab, var(--bg) 55%, rgba(0, 0, 0, 0.45));
  backdrop-filter: blur(3px);
}
.panel {
  position: absolute;
  top: 10px;
  right: 10px;
  bottom: 10px;
  width: min(var(--w), calc(100vw - 20px));
  background: var(--bg);
  border: 1px solid color-mix(in srgb, var(--ink) 25%, var(--line));
  border-radius: var(--radius-l);
  overflow: auto;
  overscroll-behavior: contain;
  box-shadow: 0 30px 80px -30px rgba(0, 0, 0, 0.6);
}
.sheet-enter-active,
.sheet-leave-active {
  transition: opacity 260ms var(--ease-out);
}
.panel.with-footer {
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
.sheet-content {
  flex: 1 1 auto;
  min-height: 0;
  min-width: 0;
  overflow: auto;
  overscroll-behavior: contain;
}
.sheet-footer { flex: none; min-width: 0; }
.sheet-enter-active .panel,
.sheet-leave-active .panel {
  transition: transform 360ms var(--ease-out);
}
.sheet-enter-from,
.sheet-leave-to {
  opacity: 0;
}
.sheet-enter-from .panel,
.sheet-leave-to .panel {
  transform: translateX(40px);
}
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  .panel {
    top: auto;
    left: 0;
    right: 0;
    bottom: 0;
    width: 100%;
    max-height: 88dvh;
    border-radius: var(--radius-l) var(--radius-l) 0 0;
    padding-bottom: env(safe-area-inset-bottom);
  }
  .sheet-enter-from .panel,
  .sheet-leave-to .panel {
    transform: translateY(60px);
  }
  .panel.with-footer { height: 88dvh; }
}
.panel.fullscreen {
  inset: 0;
  width: 100%;
  height: 100%;
  max-height: none;
  border: 0;
  border-radius: 0;
  overflow: hidden;
  padding: 0;
}
.sheet-enter-from .panel.fullscreen,
.sheet-leave-to .panel.fullscreen { transform: none; }
</style>
