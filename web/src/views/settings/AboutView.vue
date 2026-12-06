<script setup lang="ts">
import NewPip from '@/components/NewPip.vue'
import { ref } from 'vue'
import RuneLogo from '@/components/RuneLogo.vue'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import DependencyLicenses from '@/components/settings/DependencyLicenses.vue'

const hass = useHass()
const appVersion = import.meta.env.VITE_RUNEWATT_VERSION
const replay = ref(0)
</script>

<template>
  <section class="about">
    <div class="identity">
      <button class="logo-replay" type="button" :aria-label="t('ab.replay_logo')" :title="t('ab.replay_logo')" @click="replay++">
        <RuneLogo :key="replay" :animate="replay > 0" />
      </button>
      <div class="version">
      <span class="version-label">{{ t('ab.app_version') }}<NewPip id="accessibility" /></span>
      <strong data-testid="app-version">{{ appVersion }}</strong>
      </div>
    </div>
    <dl v-if="hass.mode !== 'demo' && hass.config">
      <template>
        <dt>{{ t(hass.config.runewatt_version ? 'ab.server_version' : 'ab.ha_version') }}</dt>
        <dd data-testid="server-version">{{ hass.config.runewatt_version ?? hass.config.version }}</dd>
        <template v-if="hass.config.runewatt_version">
          <dt>{{ t('ab.compatibility') }}</dt><dd>{{ hass.config.version }}</dd>
        </template>
      </template>
    </dl>
    <p v-if="hass.mode === 'demo'">{{ t('ab.demo') }}</p>
    <p v-else-if="hass.config?.runewatt_version">{{ t('ab.compatibility_hint') }}</p>
    <nav class="project-links" :aria-label="t('settings.page.about')">
      <a href="https://github.com/Runewatt/Runewatt#readme" target="_blank" rel="noopener noreferrer">{{ t('ab.docs') }}</a>
      <a href="https://github.com/Runewatt/Runewatt/releases" target="_blank" rel="noopener noreferrer">{{ t('ab.releases') }}</a>
      <a href="https://github.com/Runewatt/Runewatt/issues" target="_blank" rel="noopener noreferrer">{{ t('ab.issues') }}</a>
      <a href="https://github.com/Runewatt/Runewatt" target="_blank" rel="noopener noreferrer">{{ t('ab.project') }}</a>
    </nav>
    <DependencyLicenses />
  </section>
</template>

<style scoped>
.about { display: grid; gap: 20px; max-width: 720px; }
.identity { display: flex; align-items: center; gap: 20px; }
.logo-replay { flex: 0 0 72px; width: 72px; padding: 0; border: 0; border-radius: 17px; background: transparent; cursor: pointer; }
.logo-replay:focus-visible { outline: 3px solid var(--accent); outline-offset: 5px; }
dl { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 12px 24px; margin: 0; }
.version { display: grid; gap: 4px; }
.version-label { color: var(--ink-muted); font-size: var(--t-s); }
.version strong { font-size: var(--t-3xl); line-height: 1.2; font-variant-numeric: tabular-nums; letter-spacing: -0.025em; }
dt, p { color: var(--ink-muted); }
dd { margin: 0; font-weight: 700; overflow-wrap: anywhere; }
p { margin: 0; }
.project-links a { text-decoration: underline; text-decoration-thickness: 1px; }
.project-links { display: flex; flex-wrap: wrap; gap: 12px 24px; }
</style>
