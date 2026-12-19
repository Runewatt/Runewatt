<script setup lang="ts">
import NewPip from '@/components/NewPip.vue'
import { onMounted, ref } from 'vue'
import { RouterLink } from 'vue-router'
import RuneLogo from '@/components/RuneLogo.vue'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import DependencyLicenses from '@/components/settings/DependencyLicenses.vue'
import { useUpdates } from '@/settings/updates'
import { vBusy } from '@/composables/busy'

const hass = useHass()
const appVersion = import.meta.env.VITE_RUNEWATT_VERSION
const replay = ref(0)
// Admins see how updates stand, with Check now, and Update now when a newer release is out; the rest is under Settings › Server › Updates.
const updates = useUpdates()
onMounted(() => void updates.load())
</script>

<template>
  <section class="about">
    <div class="identity">
      <button class="logo-replay" type="button" :aria-label="t('ab.replay_logo')" :title="t('ab.replay_logo')" @click="replay++">
        <RuneLogo :key="replay" />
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
    <div v-if="updates.view.value" class="updates" data-testid="about-updates">
      <span class="updates-label">{{ t('ab.updates') }}<NewPip id="updates-compact" /></span>
      <span class="updates-line">
        <strong :class="{ pending: updates.pending.value }" data-testid="about-updates-state">{{ updates.state.value }}</strong>
        <span class="muted">{{ updates.checked.value }}</span>
        <button v-busy="updates.busy.value" class="linkish" type="button" data-testid="about-check" @click="updates.check()">{{ t('upd.check') }}</button>
        <button v-if="updates.canInstall.value || updates.installBusy.value" v-busy="updates.installBusy.value" class="linkish" type="button" data-testid="about-install" @click="updates.install()">{{ t('upd.install') }}</button>
        <RouterLink to="/settings/server">{{ t('upd.settings') }}</RouterLink>
      </span>
    </div>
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
.logo-replay { flex: 0 0 auto; width: clamp(88px, 20vw, 128px); padding: 0; border: 0; border-radius: 23%; background: transparent; cursor: pointer; }
.logo-replay:focus-visible { outline: 3px solid var(--accent); outline-offset: 5px; }
dl { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 12px 24px; margin: 0; }
.version { display: grid; gap: 4px; }
.version-label { color: var(--ink-muted); font-size: var(--t-s); }
.version strong { font-size: var(--t-3xl); line-height: 1.2; font-variant-numeric: tabular-nums; letter-spacing: -0.025em; }
dt, p { color: var(--ink-muted); }
dd { margin: 0; font-weight: var(--weight-strong); overflow-wrap: anywhere; }
p { margin: 0; }
.updates { display: grid; gap: 4px; }
.updates-label { color: var(--ink-muted); }
.updates-line { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 12px; }
.updates-line .pending { color: var(--accent); }
.updates-line .muted { color: var(--ink-muted); font-size: var(--t-s); }
.linkish, .updates-line a { padding: 0; border: 0; background: none; color: inherit; font: inherit; font-size: var(--t-s); text-decoration: underline; text-decoration-thickness: 1px; cursor: pointer; }
.linkish:disabled { cursor: default; opacity: 0.6; }
.project-links a { text-decoration: underline; text-decoration-thickness: 1px; }
.project-links { display: flex; flex-wrap: wrap; gap: 12px 24px; }
</style>
