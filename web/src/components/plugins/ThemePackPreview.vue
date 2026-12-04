<script setup lang="ts">
import { computed, onMounted, onBeforeUnmount, ref } from 'vue'
import { useHass } from '@/stores/hass'
import type { RegistryPlugin, ThemePackSummary } from '@/plugins/types'
const props = defineProps<{ themes: ThemePackSummary['themes']; source?: RegistryPlugin }>()
const hass = useHass()
const root = ref<HTMLElement | null>(null)
const loaded = ref<ThemePackSummary['themes'] | null>(null)
const status = ref('Loading preview...')
const themes = computed(() => loaded.value ?? props.themes)
let observer: IntersectionObserver | undefined
async function load() {
  observer?.disconnect()
  if (!hass.conn || !props.source) return
  try {
    const p = await hass.conn.sendMessagePromise<RegistryPlugin>({ type: 'runewatt/plugins/inspect', ref: props.source.ref })
    loaded.value = p.theme_pack?.themes ?? []
    if (!loaded.value.length) status.value = 'No preview in this package.'
  } catch { status.value = 'Preview unavailable.' }
}
onMounted(() => {
  if (themes.value.length || !props.source?.listing_only) return
  if (typeof IntersectionObserver === 'undefined') { void load(); return }
  observer = new IntersectionObserver((entries) => { if (entries.some((e) => e.isIntersecting)) void load() })
  if (root.value) observer.observe(root.value)
})
onBeforeUnmount(() => observer?.disconnect())
const color = (value: string | undefined, fallback: string) => value && /^#[0-9a-f]{3,8}$/i.test(value) ? value : fallback
</script>
<template>
  <div ref="root" class="previews">
    <div v-for="theme in themes" :key="theme.id" class="preview" :style="{ background: color(theme.palette?.bg, 'var(--bg)'), color: color(theme.palette?.ink, 'var(--ink)') }">
      <strong>{{ theme.name }}</strong>
      <div class="tiles" aria-hidden="true">
        <div v-for="n in 3" :key="n" :style="{ background: color(theme.palette?.surface, 'var(--surface)'), borderColor: color(theme.palette?.line, 'var(--line)') }">
          <i :style="{ background: color(n === 1 ? theme.palette?.glow : theme.palette?.accent, 'var(--accent)') }"></i>
          <span></span><small></small>
        </div>
      </div>
    </div>
    <p v-if="!themes.length" class="sub">{{ status }}</p>
  </div>
</template>
<style scoped>
.previews { display: grid; gap: 8px; min-width: 0; }
.preview { padding: 14px; border-radius: 12px; border: 1px solid var(--line); }
.preview strong { font-size: 14px; }
.tiles { display: flex; gap: 8px; margin-top: 12px; }
.tiles > div { flex: 1; padding: 10px; border: 1px solid; border-radius: 8px; }
i { display: block; width: 18px; height: 18px; border-radius: 50%; margin-bottom: 12px; }
.tiles span, .tiles small { display: block; width: 75%; height: 4px; background: currentColor; border-radius: 2px; }
.tiles small { width: 45%; opacity: .6; margin-top: 5px; }
</style>
