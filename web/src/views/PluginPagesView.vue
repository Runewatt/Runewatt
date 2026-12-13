<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useHass } from '@/stores/hass'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import type { IconName } from '@/components/icons'
import { t } from '@/i18n'
import { usePluginPages } from '@/plugin-ui/pageList'
import { pageKey, pageLocation, type PluginPage } from '@/plugin-ui/types'

const hass = useHass()
const list = usePluginPages()
const search = ref('')
const device = (p: PluginPage) => (p.entity_id ? (hass.entities[p.entity_id]?.attributes.friendly_name ?? p.entity_id) : null)
const shown = computed(() => {
  const q = search.value.trim().toLowerCase()
  return list.pages.filter((p) => !q || `${p.title} ${p.plugin_name} ${device(p) ?? ''}`.toLowerCase().includes(q))
})
const iconOf = (p: PluginPage): IconName => (p.icon?.includes(':') ? (p.icon as IconName) : 'grid')
onMounted(() => void list.refresh())
</script>

<template>
  <div class="page">
    <header class="head">
      <h1>{{ t('plugin_ui.pages') }}<NewPip id="plugin-pages" /></h1>
      <p class="sub">{{ t('pu.pages_sub') }}</p>
    </header>
    <label v-if="list.pages.length > 6" class="searchbox">
      <Icon name="search" :size="18" />
      <input v-model="search" type="search" class="sinput" :placeholder="t('pu.find')" :aria-label="t('pu.find_label')" />
    </label>
    <p v-if="list.error" class="err" role="alert">{{ list.error }}</p>
    <ul class="pages">
      <li v-for="p in shown" :key="pageKey(p)">
        <RouterLink class="card" :to="pageLocation(p)">
          <span class="icon-tile"><Icon :name="iconOf(p)" :size="22" /></span>
          <span class="text">
            <strong>{{ p.title }}</strong>
            <span v-if="device(p)" class="device">{{ device(p) }}</span>
            <small>{{ p.plugin_name }}</small>
          </span>
          <Icon name="chevron" :size="18" class="go" />
        </RouterLink>
      </li>
    </ul>
    <p v-if="!list.error && !list.pages.length" class="none">{{ t('pu.none') }}</p>
  </div>
</template>

<style scoped>
.page {
  max-width: 1100px;
}
.head h1 {
  font-size: var(--t-3xl);
  font-stretch: 85%;
  display: flex;
  align-items: center;
  gap: 10px;
}
.sub {
  color: var(--ink-muted);
  margin-top: 6px;
  max-width: 60ch;
}
.searchbox {
  display: flex;
  align-items: center;
  gap: 10px;
  max-width: 420px;
  margin-top: 22px;
  padding: 0 16px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  border: 1.5px solid var(--line);
  color: var(--ink-muted);
}
.searchbox:focus-within {
  border-color: var(--accent);
}
.sinput {
  flex: 1;
  min-width: 0;
  min-height: 46px;
  border: 0;
  background: transparent;
  outline: none;
  color: var(--ink);
}
.pages {
  list-style: none;
  margin: 26px 0 0;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
  gap: 12px;
}
.card {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 16px 18px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  color: var(--ink);
  text-decoration: none;
  transition: background-color 160ms;
}
.card:hover {
  background: var(--surface-2);
}
.icon-tile {
  flex: none;
  display: grid;
  place-items: center;
  width: 44px;
  height: 44px;
  border-radius: var(--radius-s);
  background: var(--selection-soft);
  color: var(--selection);
}
.text {
  flex: 1;
  min-width: 0;
  display: grid;
  gap: 2px;
}
.text strong {
  font-size: var(--t-m);
}
.device {
  font-size: var(--t-s);
}
.text small {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.go {
  flex: none;
  color: var(--ink-faint);
}
.none,
.err {
  margin-top: 22px;
  color: var(--ink-muted);
}
</style>
