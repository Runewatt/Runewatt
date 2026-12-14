<script setup lang="ts">
// Screen mode (docs/dashboards.md): one card of a dashboard over the whole page, with nothing of the
// app around it, for a wall tablet or a photo frame. While it's up the screen stays on (asked for again
// whenever the page comes back), the pointer hides when it's still, and everything drifts a few pixels
// now and then so nothing burns into the panel. Signed-in people leave with Esc or the corner button,
// which shows when the pointer moves; a share link has no way out.
import { onBeforeUnmount, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { t } from '@/i18n'

const props = defineProps<{ canExit: boolean }>()
const emit = defineEmits<{ exit: [] }>()

/** The pointer (and the exit button) hide after this long without moving. */
const IDLE_MS = 3000
/** How often, and how far, everything moves. */
const DRIFT_MS = 120_000
const DRIFT_PX = 4

const idle = ref(false)
const drift = ref({ x: 0, y: 0 })
let idleTimer: ReturnType<typeof setTimeout> | null = null
let driftTimer: ReturnType<typeof setInterval> | null = null
let lock: WakeLockSentinel | null = null
let gone = false

async function keepAwake() {
  if (gone || lock || typeof navigator === 'undefined' || !('wakeLock' in navigator) || document.visibilityState !== 'visible') return
  try {
    const l = await navigator.wakeLock.request('screen')
    if (gone) return void l.release()
    lock = l
    l.addEventListener('release', () => {
      if (lock === l) lock = null
    })
  } catch {
    // Refused: low battery, power saving. Asked again when the page comes back.
  }
}
const onVisibility = () => void keepAwake()

function moved() {
  idle.value = false
  if (idleTimer) clearTimeout(idleTimer)
  idleTimer = setTimeout(() => (idle.value = true), IDLE_MS)
}
function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape' && props.canExit) {
    e.preventDefault()
    emit('exit')
  }
}
const step = () => Math.round((Math.random() * 2 - 1) * DRIFT_PX)

onMounted(() => {
  void keepAwake()
  document.addEventListener('visibilitychange', onVisibility)
  document.addEventListener('keydown', onKey)
  moved()
  driftTimer = setInterval(() => (drift.value = { x: step(), y: step() }), DRIFT_MS)
})
onBeforeUnmount(() => {
  gone = true
  document.removeEventListener('visibilitychange', onVisibility)
  document.removeEventListener('keydown', onKey)
  if (idleTimer) clearTimeout(idleTimer)
  if (driftTimer) clearInterval(driftTimer)
  void lock?.release()
  lock = null
})
</script>

<template>
  <Teleport to="body">
    <div class="screen" :class="{ idle }" data-testid="screen-mode" @pointermove="moved" @pointerdown="moved">
      <div class="stage" :style="{ transform: `translate(${drift.x}px, ${drift.y}px)` }">
        <slot />
      </div>
      <button v-if="canExit" class="exit" type="button" :aria-label="t('scm.exit')" :title="t('scm.exit_tip')" @click="emit('exit')">
        <Icon name="close" :size="20" />
      </button>
    </div>
  </Teleport>
</template>

<style scoped>
.screen {
  position: fixed;
  inset: 0;
  z-index: 110;
  background: var(--bg, #000);
  overflow: hidden;
}
.screen.idle {
  cursor: none;
}
.stage {
  position: absolute;
  inset: 0;
  transition: transform 4s ease;
}
.exit {
  position: absolute;
  top: max(12px, env(safe-area-inset-top));
  right: max(12px, env(safe-area-inset-right));
  z-index: 2;
  display: grid;
  place-items: center;
  width: 44px;
  height: 44px;
  border: 0;
  border-radius: 50%;
  background: rgb(0 0 0 / 0.5);
  color: #fff;
  cursor: pointer;
  transition: opacity 0.3s ease;
}
.idle .exit {
  opacity: 0;
  pointer-events: none;
}
.exit:focus-visible {
  opacity: 1;
  pointer-events: auto;
}
@media (prefers-reduced-motion: reduce) {
  .stage {
    transition: none;
  }
}
</style>
