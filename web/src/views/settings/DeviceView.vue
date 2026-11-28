<script setup lang="ts">
// Settings › This device: Runewatt as an app on this phone, tablet or computer (docs/ui.md, "The app").
import { computed, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { app, install, installHow, useNewRelease } from '@/pwa'

const secure = typeof window !== 'undefined' && window.isSecureContext
const how = computed(() => installHow())
const declined = ref(false)

async function installNow() {
  declined.value = !(await install())
}
</script>

<template>
  <section class="card" aria-label="The app" data-testid="device">
    <h2><Icon name="download" :size="18" />The app<NewPip id="app" /></h2>
    <p class="hint">
      Install Runewatt to open it from your home screen or app list, in a window of its own. It's this same page, no app store: it
      updates itself with each release and opens at once, even on a slow connection.
    </p>

    <p v-if="app.installed" class="done" data-testid="installed"><Icon name="check" :size="18" />Runewatt is installed on this device, and open as the app now.</p>
    <p v-else-if="!secure" class="hint" data-testid="install-why-not">
      Browsers only install apps from secure pages: an https address, or localhost on the computer Runewatt runs on. The Tailscale guide in
      the docs gives your home an https address in a few minutes.
    </p>
    <template v-else-if="how === 'prompt'">
      <button class="btn btn-primary" type="button" data-testid="install" @click="installNow"><Icon name="download" :size="18" />Install Runewatt</button>
      <p v-if="declined" class="hint">Not installed. You can install it later from here, or from the browser's menu.</p>
    </template>
    <ol v-else-if="how === 'ios'" class="steps" data-testid="install-ios">
      <li>Open this page in Safari.</li>
      <li>Tap <strong>Share</strong> <Icon name="share" :size="16" />, then <strong>Add to Home Screen</strong>.</li>
      <li>Tap <strong>Add</strong>. Runewatt is on your home screen.</li>
    </ol>
    <p v-else class="hint" data-testid="install-menu">
      Look in the browser's menu for <strong>Install Runewatt</strong> or <strong>Add to Home screen</strong> (Chrome and Edge also show an install
      button in the address bar). Firefox on a computer doesn't install apps; Firefox on Android does, from its menu.
    </p>
  </section>

  <section class="card" aria-label="Updates">
    <h2><Icon name="restart" :size="18" />Updates</h2>
    <template v-if="app.updateReady">
      <p class="hint">A new version of Runewatt is ready.</p>
      <button class="btn btn-primary" type="button" data-testid="reload" @click="useNewRelease"><Icon name="restart" :size="18" />Reload</button>
    </template>
    <p v-else class="hint">When Runewatt is updated, this device gets the new version the next time it's opened, or offers to reload.</p>
  </section>
</template>

<style scoped>
.card {
  display: grid;
  gap: 12px;
  max-width: 640px;
  margin-bottom: 20px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-l);
  margin: 0;
}
.hint {
  color: var(--ink-muted);
  margin: 0;
}
.card > .btn {
  justify-self: start;
}
.done {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
}
.steps {
  margin: 0;
  padding-left: 1.4em;
  display: grid;
  gap: 6px;
}
.steps :deep(svg) {
  vertical-align: -3px;
}
</style>
