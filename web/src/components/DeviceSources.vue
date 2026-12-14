<script setup lang="ts">
// "Comes from": the plugins that provide a device several plugins found (joined by the MAC at
// its address, see docs/ui.md). The owner can show only one plugin's entities (the others are
// hidden, not removed), show all again, or separate a plugin's part into a device of its own.
import { computed } from 'vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { sourceName } from '@/plugins/sourceName'
import { useHass } from '@/stores/hass'
import { usePlugins } from '@/stores/plugins'
import { useToasts } from '@/stores/toasts'
import { t } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ deviceId: string }>()
const hass = useHass()
const plugins = usePlugins()
const toasts = useToasts()
// One change at a time: the pressed button shows it's working; the others wait.
const busy = useBusy()
const other = (key: string) => busy.any.value && !busy.is(key)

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

async function send(key: string, msg: Record<string, unknown> & { type: string }) {
  if (busy.any.value) return false
  markSeen('device-sources')
  return !!(await busy.run(key, async () => {
    try {
      await hass.edit(msg)
      return true
    } catch {
      return false
    }
  }))
}
const prefer = (platform: string | null) => send(`prefer:${platform ?? ''}`, { type: 'runewatt/device/prefer_source', device_id: props.deviceId, platform })
async function separate(platform: string, name: string) {
  if (busy.any.value || !confirm(t('ent.source_separate_q', { name }))) return
  if (await send(`separate:${platform}`, { type: 'runewatt/device/separate', device_id: props.deviceId, platform })) toasts.push(t('ent.source_separated', { name }))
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
        <button v-if="preferred !== s.platform" v-busy="busy.is(`prefer:${s.platform}`)" type="button" class="btn btn-small" :disabled="other(`prefer:${s.platform}`)" @click="prefer(s.platform)">{{ t('ent.source_only') }}</button>
        <button v-if="s.separable" v-busy="busy.is(`separate:${s.platform}`)" type="button" class="btn btn-small" :disabled="other(`separate:${s.platform}`)" @click="separate(s.platform, s.name)">{{ t('ent.source_separate') }}</button>
      </li>
    </ul>
    <button v-if="preferred" v-busy="busy.is('prefer:')" type="button" class="link" :disabled="other('prefer:')" @click="prefer(null)">{{ t('ent.source_all') }}</button>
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
