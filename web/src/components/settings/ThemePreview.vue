<script setup lang="ts">
import { computed } from 'vue'
import { t } from '@/i18n'
import { themeVars } from '@/themes/apply'
import type { Theme } from '@/themes/schema'

const props = defineProps<{ theme: Theme }>()
// The preview is its own theme scope: the same compiled variables a dashboard scope will get.
const vars = computed(() => themeVars(props.theme))
</script>

<template>
  <div class="pv" :style="vars" aria-hidden="true">
    <div class="pv-head">
      <span class="pv-title">{{ t('te.pv_room') }}</span>
      <span class="pv-chip"></span>
    </div>
    <div class="pv-grid">
      <div class="pv-tile lit">
        <span class="pv-bulb"></span>
        <span class="pv-line"></span>
        <span class="pv-line short"></span>
      </div>
      <div class="pv-tile">
        <svg viewBox="0 0 40 40" class="pv-dial" aria-hidden="true">
          <path d="M8 31a15 15 0 1 1 24 0" class="track" />
          <path d="M8 31a15 15 0 0 1 17-23" class="heat" />
        </svg>
        <span class="pv-line short"></span>
      </div>
      <div class="pv-tile">
        <span class="pv-toggle"><span></span></span>
        <span class="pv-line"></span>
        <span class="pv-dots"><i class="lock"></i><i class="open"></i><i class="cool"></i></span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.pv {
  position: relative;
  overflow: hidden;
  isolation: isolate;
  background-color: var(--bg);
  background-image: var(--page-art);
  background-size: var(--page-art-size);
  background-position: var(--page-art-position, 0 0);
  color: var(--ink);
  text-shadow: var(--text-glow);
  border-radius: calc(var(--radius-m) * 0.7);
  padding: 10px;
  display: grid;
  gap: 8px;
  outline: var(--outline-w) solid var(--line);
  outline-offset: -1px;
  font-family: var(--font-display);
}
.pv::after {
  content: '';
  position: absolute;
  inset: 0;
  pointer-events: none;
  opacity: calc(var(--scanlines) * 0.5);
  background: repeating-linear-gradient(to bottom, transparent 0 2px, color-mix(in srgb, var(--shadow) 35%, transparent) 2px 3px);
}
.pv-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.pv-title {
  font-size: 12px;
  font-weight: var(--display-weight, 700);
  font-variant-caps: var(--title-caps, normal);
  text-transform: var(--title-transform, none);
  letter-spacing: calc(var(--tracking, 0em) - 0.01em);
}
.pv-chip {
  width: 26px;
  height: 10px;
  border-radius: var(--radius-pill);
  background: var(--accent);
}
.pv-grid {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 6px;
}
.pv-tile {
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border-radius: calc(var(--radius-s) * 0.8);
  padding: 7px;
  display: grid;
  align-content: start;
  gap: 4px;
  min-height: 58px;
  box-shadow: var(--elev-1);
  /* The theme's edge (double, dashed, engraved…), drawn inside so tiles keep their size. */
  outline: var(--outline);
  outline-offset: calc(var(--outline-w) * -1);
}
.pv-tile.lit {
  background: linear-gradient(160deg, color-mix(in oklab, var(--state-light) 30%, var(--surface)), var(--surface) 70%);
}
.pv-bulb {
  width: 12px;
  height: 12px;
  border-radius: var(--radius-dot);
  background: var(--state-light);
  box-shadow: 0 0 calc(10px * var(--glow-k)) var(--state-light);
  margin-bottom: 4px;
}
.pv-line {
  height: 4px;
  width: 80%;
  border-radius: 2px;
  background: var(--ink);
}
.pv-line.short {
  width: 50%;
  background: var(--ink-muted);
}
.pv-dial {
  width: 26px;
  height: 26px;
  fill: none;
  stroke-width: 4.5;
  stroke-linecap: round;
}
.pv-dial .track {
  stroke: var(--surface-3);
}
.pv-dial .heat {
  stroke: var(--state-heat);
}
.pv-toggle {
  width: 24px;
  height: 13px;
  border-radius: var(--radius-pill);
  background: var(--on);
  display: flex;
  justify-content: flex-end;
  padding: 2px;
  margin-bottom: 3px;
}
.pv-toggle span {
  width: 9px;
  height: 9px;
  border-radius: var(--radius-dot);
  background: var(--surface-solid);
}
.pv-dots {
  display: flex;
  gap: 3px;
  margin-top: 2px;
}
.pv-dots i {
  width: 7px;
  height: 7px;
  border-radius: var(--radius-dot);
}
.pv-dots .lock {
  background: var(--state-locked);
}
.pv-dots .open {
  background: var(--state-open);
}
.pv-dots .cool {
  background: var(--state-cool);
}
</style>
