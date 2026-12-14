<script setup lang="ts">
import { useThemeStore } from '@/stores/theme'
import { fromAppTheme } from './theme'
import { themeFamilies } from '@/themes/families'
import { computed } from 'vue'
import { RouterLink } from 'vue-router'
import Sheet from '@/components/Sheet.vue'
import Icon from '@/components/Icon.vue'
import ThemeSwatch from './ThemeSwatch.vue'
import ThemeFamilyChoice from './ThemeFamilyChoice.vue'
import { useDashboards } from './store'
import { t as tr } from '@/i18n'

defineProps<{ open: boolean; current: string | null | undefined }>()
const emit = defineEmits<{ close: []; pick: [ref: string | null] }>()
const store = useDashboards()
const appTheme = useThemeStore()
const appThemes = computed(() => themeFamilies(appTheme.sharedThemes).flatMap(f => f.palettes.map(t => ({ ref: `app:${t.id}`, name: f.palettes.length > 1 ? `${f.id.startsWith('classic-') ? 'Classic' : f.palettes[0]!.name} · ${t.name}` : t.name, theme: fromAppTheme(t) }))))
const groups = computed(() => {
  const user = store.themes.filter((t) => t.source === 'user')
  const packs = new Map<string, typeof store.themes>()
  for (const t of store.themes.filter((x) => x.source === 'pack')) {
    const k = t.pack_name ?? t.pack_id ?? tr('tp.pack_fallback')
    packs.set(k, [...(packs.get(k) ?? []), t])
  }
  return { user, packs: [...packs] }
})
function families(entries: typeof store.themes) {
  const grouped = new Map<string, typeof store.themes>()
  for (const t of entries) { const key = `${t.pack_id}/${t.theme.family ?? t.ref}`; grouped.set(key, [...(grouped.get(key) ?? []), t]) }
  return [...grouped.values()]
}
const imageOf = (t: (typeof store.themes)[number]) => (t.theme.background?.kind === 'image' ? store.resolveAsset(t.theme.background.asset) : null)
</script>

<template>
  <Sheet :open="open" labelledby="tp-title" width="560px" @close="emit('close')">
    <div class="sheet">
      <div class="sheet-header">
        <h2 id="tp-title">{{ tr('tp.title') }}</h2>
        <button class="icon-btn" type="button" :aria-label="tr('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>
      <p class="lead">{{ tr('tp.lead') }}</p>
      <div class="grid">
        <button class="opt" :class="{ on: !current }" type="button" @click="emit('pick', null)">
          <ThemeSwatch :theme="null" />
          <span class="name">{{ tr('tp.follow') }}</span>
          <span class="src">{{ tr('tp.follow_sub', { page: tr('settings.page.appearance') }) }}</span>
        </button>
      </div>
      <h3>{{ tr('tp.app_themes') }}</h3>
      <div class="grid">
        <button v-for="t in appThemes" :key="t.ref" class="opt" :class="{ on: current === t.ref }" type="button" @click="emit('pick', t.ref)">
          <ThemeSwatch :theme="t.theme" /><span class="name">{{ t.name }}</span>
        </button>
      </div>
      <template v-for="[name, list] in groups.packs" :key="name">
        <h3>{{ name }} <span>{{ tr('tp.pack') }}</span></h3>
        <div class="grid">
          <ThemeFamilyChoice v-for="family in families(list)" :key="family[0]!.ref" :entries="family" :current="current" @pick="emit('pick', $event)" />
        </div>
      </template>
      <template v-if="groups.user.length">
        <h3>{{ tr('tp.yours') }}</h3>
        <div class="grid">
          <button v-for="t in groups.user" :key="t.ref" class="opt" :class="{ on: current === t.ref }" type="button" @click="emit('pick', t.ref)">
            <ThemeSwatch :theme="t.theme" :image="imageOf(t)" />
            <span class="name">{{ t.theme.name }}</span>
            <span class="src">{{ t.theme.scheme === 'dark' ? tr('ap.dark') : tr('ap.light') }}</span>
          </button>
        </div>
      </template>
      <footer>
        <RouterLink class="btn btn-small" to="/dashboards/themes" @click="emit('close')"><Icon name="brush" :size="16" /> {{ tr('tp.make') }}</RouterLink>
        <RouterLink class="btn btn-small btn-ghost" to="/plugins?browse=theme" @click="emit('close')"><Icon name="package" :size="16" /> {{ tr('tp.get') }}</RouterLink>
      </footer>
    </div>
  </Sheet>
</template>

<style scoped>
.sheet {
  display: grid;
  gap: 14px;
  padding: 24px;
}
.sheet-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
h2 {
  font-size: var(--t-xl);
}
.lead {
  color: var(--ink-muted);
  line-height: 1.5;
  font-size: var(--t-s);
}
h3 {
  font-size: var(--t-m);
  margin-top: 6px;
}
h3 span {
  color: var(--ink-muted);
  font-weight: 400;
  font-size: var(--t-s);
}
.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
  gap: 12px;
}
.opt {
  display: grid;
  gap: 4px;
  text-align: left;
  padding: 8px;
  border-radius: var(--radius-m);
  border: 2px solid transparent;
  transition: border-color 140ms, background-color 140ms;
}
.opt:hover {
  background: var(--surface-2);
}
.opt.on {
  border-color: var(--accent);
  background: var(--accent-soft);
}
.name {
  font-weight: var(--weight-strong);
  margin-top: 4px;
}
.src {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  line-height: 1.35;
}
footer {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 4px;
}
</style>
