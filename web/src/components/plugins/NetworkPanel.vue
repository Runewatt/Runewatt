<script setup lang="ts">
// Plugins › Network: every host the last network scan saw, what it is and what it offers,
// findable by any of it. Scanning only listens and asks (runewatt/plugins/scan_network).
import { computed, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import DeviceInspector from './DeviceInspector.vue'
import { t } from '@/i18n'
import { markSeen } from '@/news'
import { usePlugins } from '@/stores/plugins'
import { useNetwork } from '@/stores/network'
import { KIND_ICON, byAddress, consoleStatus, hostTitle, kindLabel, serviceLabels } from '@/plugins/network'
import type { HostKind, NetworkHost } from '@/plugins/types'

const props = defineProps<{ q: string }>()
const emit = defineEmits<{ review: [pluginId: string] }>()
const network = useNetwork()
const plugins = usePlugins()
const only = ref<HostKind | null>(null)
const inspecting = ref<NetworkHost | null>(null)
function inspect(h: NetworkHost) {
  inspecting.value = h
  markSeen('device-inspector')
}

onMounted(() => {
  if (!network.view) void network.load()
})

const hosts = computed(() => [...(network.view?.hosts ?? [])].sort(byAddress))
const haystack = (h: NetworkHost) =>
  [h.name, h.hostname, h.address, h.mac, h.maker, h.model, kindLabel(h.kind), consoleStatus(h), h.console?.platform, ...serviceLabels(h), ...(h.plugins ?? []).map(pluginName)]
    .filter(Boolean)
    .join(' ')
    .toLowerCase()
const searched = computed(() => {
  const words = props.q.trim().toLowerCase().split(/\s+/).filter(Boolean)
  return words.length ? hosts.value.filter((h) => words.every((w) => haystack(h).includes(w))) : hosts.value
})
/** The kinds the search leaves, most common first, for the filter chips. */
const kinds = computed(() => {
  const n = new Map<HostKind, number>()
  for (const h of searched.value) n.set(h.kind, (n.get(h.kind) ?? 0) + 1)
  return [...n.entries()].sort((a, b) => b[1] - a[1])
})
const shown = computed(() => (only.value ? searched.value.filter((h) => h.kind === only.value) : searched.value))

const found = computed(() => new Map((plugins.discovered?.found ?? []).map((f) => [f.plugin_id, f])))
const installedIds = computed(() => new Set(plugins.installed.map((p) => p.id)))
function pluginName(id: string) {
  return found.value.get(id)?.name ?? plugins.installed.find((p) => p.id === id)?.name ?? id
}
/** The second line: what it is, its model and who made it, each once. */
function about(h: NetworkHost) {
  const parts = [kindLabel(h.kind)]
  if (h.model) parts.push(h.model)
  if (h.maker && !h.model?.toLowerCase().includes(h.maker.toLowerCase().split(' ')[0] ?? '')) parts.push(h.maker)
  return parts.join(' · ')
}
</script>

<template>
  <section class="net" data-testid="network-panel" aria-labelledby="net-h">
    <div class="net-head">
      <h2 id="net-h"><Icon name="mdi:lan" :size="18" /> {{ t('net.h') }}<NewPip id="device-inspector" /></h2>
      <button class="btn btn-small btn-primary" type="button" data-testid="network-scan" :disabled="network.scanning" @click="network.scan()">
        <Icon name="restart" :size="16" />{{ network.scanning ? t('net.scanning') : t('net.scan') }}
      </button>
    </div>
    <p class="net-hint">{{ t('net.hint') }}</p>

    <div v-if="kinds.length > 1" class="kinds" role="group" :aria-label="t('net.kinds')">
      <button type="button" class="fchip" :aria-pressed="only === null" @click="only = null">{{ t('net.all') }} <span class="n">{{ searched.length }}</span></button>
      <button v-for="[k, n] in kinds" :key="k" type="button" class="fchip" :aria-pressed="only === k" :data-kind="k" @click="only = only === k ? null : k">
        <Icon :name="KIND_ICON[k]" :size="15" />{{ kindLabel(k) }} <span class="n">{{ n }}</span>
      </button>
    </div>

    <ul v-if="shown.length" class="hosts" data-testid="network-hosts">
      <li v-for="h in shown" :key="h.address" class="host" :data-kind="h.kind">
        <span class="badge" aria-hidden="true"><Icon :name="KIND_ICON[h.kind]" :size="22" /></span>
        <div class="host-text">
          <span class="host-name">{{ hostTitle(h) }}</span>
          <span class="meta">{{ about(h) }}</span>
          <span v-if="h.console" class="now" :data-state="h.console.state" data-testid="console-status">
            <Icon :name="h.console.state === 'standby' ? 'mdi:power-sleep' : h.console.playing || h.console.in_game ? 'mdi:controller' : 'mdi:power'" :size="14" />{{ consoleStatus(h) }}
          </span>
          <span class="addr">
            <span>{{ h.address }}</span>
            <span v-if="h.hostname && h.hostname !== hostTitle(h)">{{ h.hostname }}</span>
            <span v-if="h.mac">{{ h.mac }}</span>
            <span v-if="h.private_mac" class="pill" :title="t('net.private_hint')">{{ t('net.private') }}</span>
          </span>
          <span v-if="serviceLabels(h).length || h.plugins?.length" class="chips">
            <span v-for="s in serviceLabels(h)" :key="s" class="chip">{{ s }}</span>
            <template v-for="id in h.plugins ?? []" :key="id">
              <span v-if="installedIds.has(id)" class="chip chip-plugin" :title="t('net.plugin_on')"><Icon name="check" :size="13" />{{ pluginName(id) }}</span>
              <button v-else type="button" class="chip chip-plugin chip-add" :title="t('net.plugin_add')" @click="emit('review', id)"><Icon name="plus" :size="13" />{{ pluginName(id) }}</button>
            </template>
          </span>
        </div>
        <div class="acts">
          <a v-if="h.page" class="btn btn-small" :href="h.page" target="_blank" rel="noopener noreferrer"><Icon name="external" :size="16" />{{ t('pv.dev_page') }}</a>
          <button v-if="h.kind !== 'this'" type="button" class="btn btn-small" data-testid="network-inspect" @click="inspect(h)">
            <Icon name="mdi:magnify-scan" :size="16" />{{ t('net.inspect') }}
          </button>
        </div>
      </li>
    </ul>
    <p v-else-if="hosts.length" class="meta none">{{ t('net.none', { q }) }}</p>
    <p v-else class="meta none">{{ network.scanning ? t('net.scanning') : t('net.not_yet') }}</p>
    <DeviceInspector :host="inspecting" @close="inspecting = null" />
  </section>
</template>

<style scoped>
.net-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}
.net-head h2 {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  font-size: var(--t-m);
}
.net-hint {
  margin: 4px 0 12px;
  color: var(--ink-muted);
  font-size: var(--t-s);
  max-width: 70ch;
}
.kinds {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin: 0 0 12px;
}
.fchip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 34px;
  padding: 0 12px;
  border-radius: 99px;
  font-weight: 700;
  font-size: var(--t-s);
  color: var(--ink-muted);
  background: var(--surface);
  border: 1px solid var(--line);
}
.fchip[aria-pressed='true'] {
  background: var(--ink);
  color: var(--bg);
  border-color: var(--ink);
}
.fchip .n {
  font-weight: 500;
  opacity: 0.75;
  font-variant-numeric: tabular-nums;
}
.hosts {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 380px), 1fr));
  gap: 8px;
}
.host {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1.5px solid var(--line);
  min-width: 0;
}
.badge {
  display: grid;
  place-items: center;
  flex: none;
  width: 40px;
  height: 40px;
  border-radius: 12px;
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 14%, transparent);
}
.host[data-kind='this'] .badge,
.host[data-kind='router'] .badge {
  color: var(--ink);
  background: color-mix(in srgb, var(--ink) 10%, transparent);
}
.host[data-kind='unknown'] .badge,
.host[data-kind='personal'] .badge {
  color: var(--ink-muted);
  background: color-mix(in srgb, var(--ink-muted) 12%, transparent);
}
.host-text {
  display: grid;
  gap: 3px;
  min-width: 0;
  flex: 1;
}
.host-name {
  font-weight: 700;
  overflow-wrap: anywhere;
}
.meta {
  color: var(--ink-muted);
  font-size: var(--t-s);
  overflow-wrap: anywhere;
}
.now {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  justify-self: start;
  padding: 1px 9px 1px 7px;
  border-radius: 99px;
  font-size: var(--t-xs);
  font-weight: 700;
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 12%, transparent);
  overflow-wrap: anywhere;
}
.now[data-state='standby'] {
  color: var(--ink-muted);
  background: color-mix(in srgb, var(--ink-muted) 12%, transparent);
}
.addr {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 2px 10px;
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.addr .pill {
  font-family: inherit;
  padding: 1px 8px;
  border-radius: 99px;
  border: 1px solid var(--line);
  cursor: help;
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  margin-top: 4px;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 9px;
  border-radius: 99px;
  font-size: var(--t-xs);
  font-weight: 600;
  color: var(--ink);
  background: color-mix(in srgb, var(--ink) 7%, transparent);
  border: 0;
}
.chip-plugin {
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 12%, transparent);
}
button.chip-add {
  cursor: pointer;
  border: 1px dashed color-mix(in srgb, var(--accent) 55%, transparent);
}
.acts {
  flex: none;
  display: flex;
  flex-direction: column;
  align-items: stretch;
  gap: 6px;
}
.acts .btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  text-decoration: none;
}
.none {
  padding: 18px 4px;
}
@media (max-width: 520px) {
  /* One swipeable row of kinds, not a wall of them. */
  .kinds {
    flex-wrap: nowrap;
    overflow-x: auto;
    scrollbar-width: none;
  }
  .fchip {
    flex: none;
  }
  .host {
    flex-wrap: wrap;
  }
  .acts {
    flex-direction: row;
    /* Always under the text, so one button doesn't squeeze it. */
    flex-basis: calc(100% - 52px);
    margin-left: 52px;
  }
}
</style>
