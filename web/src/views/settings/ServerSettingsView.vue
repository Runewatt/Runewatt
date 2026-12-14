<script setup lang="ts">
import { computed, onMounted } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import BackupsPanel from '@/components/settings/BackupsPanel.vue'
import HaBridgeStatus from '@/components/settings/HaBridgeStatus.vue'
import HaImportPanel from '@/components/settings/HaImportPanel.vue'
import LocationPanel from '@/components/settings/LocationPanel.vue'
import RadiosPanel from '@/components/settings/RadiosPanel.vue'
import SettingField from '@/components/settings/SettingField.vue'
import UpdatesStatus from '@/components/settings/UpdatesStatus.vue'
import { t } from '@/i18n'
import { sections } from '@/settings/model'
import { useServerSettings } from '@/stores/settings'

const props = defineProps<{ page: string }>()
const store = useServerSettings()

onMounted(() => {
  if (!store.view) void store.refresh()
})

const known = computed(() => store.view?.pages.some((p) => p.id === props.page) ?? false)
const groups = computed(() => (store.view ? sections(store.view, props.page) : []))
const pending = computed(() => new Set(store.view?.restart_pending ?? []))
/** Shown by the Updates panel in place of their own fields. */
const UPDATE_KEYS = new Set(['server_updates', 'server_update_hour'])
const isUpdates = (g: { settings: { key: string }[] }) => g.settings.some((s) => s.key === 'server_updates')
const pendingHere = computed(() => groups.value.flatMap((g) => g.settings).filter((s) => pending.value.has(s.key)))
</script>

<template>
  <div class="server-settings">
    <p v-if="store.supported === false" class="note">{{ t('srv.admin_only') }}</p>
    <p v-else-if="!store.view" class="note">{{ t('srv.loading') }}</p>
    <p v-else-if="!known" class="note">{{ t('srv.no_page', { page }) }}</p>
    <template v-else>
      <HaBridgeStatus v-if="page === 'homeassistant'" />
      <div v-if="pendingHere.length" class="banner" role="status">
        <Icon name="restart" :size="18" />
        <span>{{ t('srv.restart_to', { list: pendingHere.map((s) => s.label).join(', ') }) }}</span>
      </div>
      <BackupsPanel v-if="page === 'backups'" />
      <LocationPanel v-if="page === 'home'" />
      <RadiosPanel v-if="page === 'radios'" />
      <section v-for="(g, i) in groups" :key="g.title" class="card" :aria-label="g.title">
        <h2>{{ g.title }}<NewPip v-if="i === 0" id="settings-your-language" /></h2>
        <UpdatesStatus v-if="isUpdates(g)" />
        <SettingField v-for="s in g.settings.filter((s) => !UPDATE_KEYS.has(s.key))" :key="s.key" :setting="s" :pending="pending.has(s.key)" />
      </section>
      <HaImportPanel v-if="page === 'homeassistant'" />
      <section v-if="page === 'server'" class="card" :aria-label="t('srv.startup_h')">
        <h2>{{ t('srv.startup_h') }}</h2>
        <p class="hint">{{ t('srv.startup_p') }}</p>
        <dl class="kv">
          <template v-for="s in store.view.startup" :key="s.flag">
            <dt>{{ s.label }}</dt>
            <dd>
              <span>{{ s.value }}</span>
              <code>{{ s.flag }}</code>
            </dd>
          </template>
        </dl>
      </section>
    </template>
  </div>
</template>

<style scoped>
.server-settings {
  display: grid;
  min-width: 0;
  gap: 20px;
}
.card {
  display: grid;
  min-width: 0;
  padding: 20px 24px 8px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  font-size: var(--t-l);
  margin-bottom: 8px;
}
.note,
.hint {
  color: var(--ink-muted);
  margin: 0;
}
.card .hint {
  font-size: var(--t-s);
  margin-bottom: 12px;
}
.banner {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 16px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
  color: var(--warn);
  font-weight: var(--weight-strong);
}
.kv {
  display: grid;
  grid-template-columns: minmax(120px, 180px) 1fr;
  gap: 10px 16px;
  margin: 0 0 16px;
}
.kv dt {
  color: var(--ink-muted);
}
.kv dd {
  margin: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  align-items: baseline;
  word-break: break-all;
}
.kv code {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
</style>
