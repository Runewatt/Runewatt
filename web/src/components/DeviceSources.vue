<script setup lang="ts">
// "Comes from": the plugins that provide a device several plugins found (joined by the MAC at
// its address, see docs/ui.md). The owner can show only one plugin's entities (the others are
// hidden, not removed), show all again, or separate a plugin's part into a device of its own.
import { computed, ref } from 'vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { sourceName } from '@/plugins/sourceName'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { useToasts } from '@/stores/toasts'
import { t } from '@/i18n'

const props = defineProps<{ deviceId: string }>()
const hass = useHass()
const plugins = usePlugins()
const toasts = useToasts()
const busy = ref(false)

const device = computed(() => hass.devices.find((d) => d.id === props.deviceId))
/** Each platform with its entities on the device: the ones the device carries identifiers of first. */
const sources = computed(() => {
  const out = new Map<string, number>()
  for (const [platform] of device.value?.identifiers ?? []) out.set(platform, 0)
  for (const e of hass.registry) if (e.device_id === props.deviceId) out.set(e.platform, (out.get(e.platform) ?? 0) + 1)
  return [...out].map(([platform, count]) => ({
    platform,
    count,
    name: sourceName(platform, plugins.installed),
    // Only a part the device has identifiers of can become a device of its own again.
    separable: (device.value?.identifiers ?? []).some(([p]) => p === platform),
  }))
})
const preferred = computed(() => device.value?.preferred_source ?? null)

async function send(msg: Record<string, unknown> & { type: string }) {
  if (busy.value) return
  busy.value = true
  markSeen('device-sources')
  try {
    await hass.edit(msg)
    return true
  } catch {
    return false
  } finally {
    busy.value = false
  }
}
const prefer = (platform: string | null) => send({ type: 'runewatt/device/prefer_source', device_id: props.deviceId, platform })
async function separate(platform: string, name: string) {
  if (!confirm(t('ent.source_separate_q', { name }))) return
  if (await send({ type: 'runewatt/device/separate', device_id: props.deviceId, platform })) toasts.push(t('ent.source_separated', { name }))
}
</script>

<template>
  <section v-if="sources.length > 1" class="sources" data-testid="device-sources" aria-labelledby="device-sources-title">
    <h2 id="device-sources-title">{{ t('ent.sources_title') }} <NewPip id="device-sources" /></h2>
    <p class="hint">{{ t('ent.sources_sub') }}</p>
    <ul>
      <li v-for="s in sources" :key="s.platform" :data-platform="s.platform">
        <span class="who">
          <span class="name">{{ s.name }}</span>
          <span class="count">{{ t('ent.source_count', { count: s.count }) }}<template v-if="preferred"> · {{ preferred === s.platform ? t('ent.source_shown') : t('ent.source_hidden') }}</template></span>
        </span>
        <button v-if="preferred !== s.platform" type="button" class="btn btn-small" :disabled="busy" @click="prefer(s.platform)">{{ t('ent.source_only') }}</button>
        <button v-if="s.separable" type="button" class="btn btn-small" :disabled="busy" @click="separate(s.platform, s.name)">{{ t('ent.source_separate') }}</button>
      </li>
    </ul>
    <button v-if="preferred" type="button" class="link" :disabled="busy" @click="prefer(null)">{{ t('ent.source_all') }}</button>
  </section>
</template>

<style scoped>
.sources { margin: 16px 0; padding: 16px; border: var(--outline); border-radius: var(--radius-m); background: var(--surface); }
.sources h2 { font-size: var(--t-l); display: flex; align-items: center; gap: 8px; }
.hint { color: var(--ink-muted); margin: 4px 0 8px; font-size: var(--t-s); }
ul { list-style: none; margin: 0 0 8px; padding: 0; }
li { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 8px 0; border-top: 1px solid var(--line); }
li:first-child { border-top: 0; }
.who { display: flex; flex-direction: column; flex: 1; min-width: 10em; }
.name { font-weight: var(--weight-strong); overflow-wrap: anywhere; }
.count { color: var(--ink-muted); font-size: var(--t-xs); }
</style>
