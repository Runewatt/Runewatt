<script setup lang="ts">
import { useHass } from '@/stores/hass'
import { demoSite } from '@/utils/demoSite'
import { t } from '@/i18n'

// The demo house is a pretend server in this browser. On the demo site the way on is to get
// Runewatt; in a development build, back to the sign-in page.
const hass = useHass()
</script>

<template>
  <details v-if="hass.mode === 'demo'" class="demo-notice" data-testid="demo-strip">
    <summary>{{ t('ds.lead') }}</summary>
    <div class="strip" role="note">
      <p>{{ t('ds.body') }}</p>
      <a v-if="demoSite" class="go" href="https://github.com/Runewatt/Runewatt#readme">{{ t('ds.get') }}</a>
      <button v-else type="button" class="go" data-testid="leave-demo" @click="hass.logout()">{{ t('ds.leave') }}</button>
    </div>
  </details>
</template>

<style scoped>
.demo-notice {
  position: fixed;
  right: 16px;
  /* Inside the padding under the page's last row on phones, so at the end of a page it covers nothing. */
  bottom: max(12px, env(safe-area-inset-bottom));
  z-index: 30;
  color: var(--ink);
  font-size: var(--t-s);
}
summary {
  cursor: pointer;
  padding: 6px 12px;
  border: 1px solid var(--line);
  border-radius: var(--radius-s);
  background: var(--surface-solid, var(--bg));
  box-shadow: var(--elev-1);
  font-weight: var(--weight-strong);
}
.strip {
  position: absolute;
  right: 0;
  bottom: calc(100% + 8px);
  width: min(340px, calc(100vw - 32px));
  display: grid;
  gap: 12px;
  padding: 16px;
  border: 1px solid var(--line);
  border-radius: var(--radius-m);
  background: var(--surface-solid, var(--bg));
  box-shadow: var(--elev-2);
}
.strip p { margin: 0; }
.go {
  flex: none;
  font: inherit;
  font-weight: var(--weight-strong);
  color: var(--accent);
  background: none;
  border: 0;
  padding: 0;
  cursor: pointer;
  text-decoration: none;
}
.go:hover {
  text-decoration: underline;
}
</style>
