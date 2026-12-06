<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useHass } from '@/stores/hass'
import NewPip from '@/components/NewPip.vue'
import { readerLanguage, t } from '@/i18n'
import { pageKey, pageLocation, type PluginPage } from '@/plugin-ui/types'
const hass = useHass(), pages = ref<PluginPage[]>([]), search = ref(''), error = ref('')
const shown = computed(() => pages.value.filter(p => `${p.title} ${p.plugin_name} ${p.entity_id ?? ''}`.toLowerCase().includes(search.value.toLowerCase())))
watch(readerLanguage, async () => { try { pages.value = (await hass.conn!.sendMessagePromise<PluginPage[]>({type:'runewatt/plugin_ui/list',language:readerLanguage.value})).filter(p => p.placements.includes('page')); error.value = '' } catch(e) { error.value = String(e) } }, {immediate:true})
</script>
<template><div class="plugin-pages"><h1>{{ t('plugin_ui.pages') }}<NewPip id="plugin-pages" /></h1><p>{{ t('pu.pages_sub') }}</p><input v-model="search" class="input" type="search" :placeholder="t('pu.find')" :aria-label="t('pu.find_label')" /><p v-if="error" role="alert">{{ error }}</p><div class="pages"><RouterLink v-for="p in shown" :key="pageKey(p)" class="page" :to="pageLocation(p)"><strong>{{ p.title }}</strong><span>{{ p.entity_id ? hass.entities[p.entity_id]?.attributes.friendly_name ?? p.entity_id : p.plugin_name }}</span><small>{{ p.plugin_name }}</small></RouterLink></div><p v-if="!error && !pages.length">{{ t('pu.none') }}</p></div></template>
<style scoped>.plugin-pages { padding:24px; display:grid; gap:20px; }.plugin-pages .input { max-width:420px; }.pages {display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));gap:16px;}.page {display:flex;flex-direction:column;gap:8px;padding:24px;border:1px solid var(--line);border-radius:var(--radius-l);background:var(--surface);color:var(--ink);text-decoration:none;}.page small {color:var(--ink-muted);}</style>
