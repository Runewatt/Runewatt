<script setup lang="ts">
// Plugins › Network: every host the last network scan saw, what it is and what it offers,
// findable by any of it. Scanning only listens and asks (runewatt/plugins/scan_network).
import { computed, onMounted, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import DeviceInspector from './DeviceInspector.vue'
import NetworkMap from './NetworkMap.vue'
import NetworkDeviceIcon from './NetworkDeviceIcon.vue'
import { deviceIdentity } from '@/plugins/deviceIdentity'
import { groupedNetwork, networkRows } from '@/plugins/networkGroups'
import { filterNetworkHosts } from '@/plugins/networkSearch'
import { t, type Key } from '@/i18n'
import { markSeen } from '@/news'
import { usePlugins } from '@/stores/plugins'
import { useNetwork } from '@/stores/network'
import { KIND_ICON, consoleStatus, hostTitle, kindLabel, serviceLabels } from '@/plugins/network'
import type { HostKind, NetworkHost } from '@/plugins/types'
import { vBusy } from '@/composables/busy'
import { loadJSON, saveJSON } from '@/utils/storage'

/** `opening`: whether a plugin's review is being prepared, for its Add chip's spinner. `map`: a
 *  link asked for the map. */
const props = defineProps<{ q: string; opening?: (pluginId: string) => boolean; map?: boolean }>()
const emit = defineEmits<{ review: [pluginId: string]; 'update:q': [query: string] }>()
const network = useNetwork()
const plugins = usePlugins()
const only = ref<HostKind | null>(null)
const inspecting = ref<NetworkHost | null>(null)
const VIEW_KEY = 'runewatt.network_view'
const view = ref<'list' | 'map'>(props.map || loadJSON<string>(VIEW_KEY, 'list') === 'map' ? 'map' : 'list')
watch(() => props.map, (asked) => { if (asked) look('map') })
function look(v: 'list' | 'map') {
  view.value = v
  saveJSON(VIEW_KEY, v)
  if (v === 'map') markSeen('network-map')
}
function inspect(h: NetworkHost) {
  inspecting.value = h
  markSeen('device-inspector')
  markSeen('network-device-icons')
}

onMounted(() => {
  if (!network.view) void network.load()
})

const hosts = computed(() => networkRows(network.view?.hosts ?? []))
const searched = computed(() => filterNetworkHosts(hosts.value, props.q, pluginName))
/** Keep the selected kind reachable even when search leaves it with no matches. */
const kinds = computed(() => {
  const n = new Map<HostKind, number>()
  for (const h of searched.value) {
    const kind = deviceIdentity(h).kind
    n.set(kind, (n.get(kind) ?? 0) + 1)
  }
  if (only.value && !n.has(only.value)) n.set(only.value, 0)
  return [...n.entries()].sort((a, b) => b[1] - a[1] || kindLabel(a[0]).localeCompare(kindLabel(b[0])))
})
const shown = computed(() => (only.value ? searched.value.filter((h) => deviceIdentity(h).kind === only.value) : searched.value))
const groups = computed(() => groupedNetwork(shown.value))
const filtered = computed(() => !!props.q.trim() || only.value !== null)
function clearFilters() {
  only.value = null
  emit('update:q', '')
}

const found = computed(() => new Map((plugins.discovered?.found ?? []).map((f) => [f.plugin_id, f])))
const installedIds = computed(() => new Set(plugins.installed.map((p) => p.id)))
function pluginName(id: string) {
  return found.value.get(id)?.name ?? plugins.installed.find((p) => p.id === id)?.name ?? id
}
/** The second line: what it is, its model and who made it, each once. */
function about(h: NetworkHost) {
  const identity = deviceIdentity(h)
  const parts = [kindLabel(identity.kind)]
  if (h.model || identity.product) parts.push(h.model || identity.product!)
  if (h.maker && !h.model?.toLowerCase().includes(h.maker.toLowerCase().split(' ')[0] ?? '')) parts.push(h.maker)
  return parts.join(' · ')
}
</script>

<template>
  <section id="network-panel" tabindex="-1" class="net" data-testid="network-panel" aria-labelledby="net-h">
    <div class="net-head">
      <h2 id="net-h"><Icon name="mdi:lan" :size="18" /> {{ t('net.h') }}<NewPip id="network-device-icons" /></h2>
      <div class="net-acts">
      <div v-if="hosts.length" class="seg" role="radiogroup" v-roving :aria-label="t('net.view')" data-testid="network-view">
        <button type="button" role="radio" :aria-checked="view === 'list'" data-view="list" @click="look('list')"><Icon name="mdi:format-list-bulleted" :size="16" />{{ t('net.view_list') }}</button>
        <button type="button" role="radio" :aria-checked="view === 'map'" data-view="map" @click="look('map')"><Icon name="mdi:sitemap" :size="16" />{{ t('net.view_map') }}<NewPip id="network-map" /></button>
      </div>
      <button v-busy="network.scanning" class="btn btn-small btn-primary" type="button" data-testid="network-scan" @click="network.scan()">
        <Icon name="restart" :size="16" />{{ t('net.scan') }}
      </button>
      </div>
    </div>
    <p class="net-hint">{{ t('net.hint') }}</p>

    <div v-if="hosts.length" class="filter-summary">
      <span class="meta" role="status" data-testid="network-result-count">{{ t('net.results', { count: shown.length, total: hosts.length }) }}</span>
      <button v-if="filtered" type="button" class="link" data-testid="network-clear-filters" @click="clearFilters">{{ t('net.clear') }}</button>
    </div>
    <div v-if="kinds.length > 1 || only" class="kinds" role="group" :aria-label="t('net.kinds')">
      <button type="button" class="fchip" :aria-pressed="only === null" @click="only = null">{{ t('net.all') }} <span class="n">{{ searched.length }}</span></button>
      <button v-for="[k, n] in kinds" :key="k" type="button" class="fchip" :aria-pressed="only === k" :data-kind="k" @click="only = only === k ? null : k">
        <Icon :name="KIND_ICON[k]" :size="15" />{{ kindLabel(k) }} <span class="n">{{ n }}</span>
      </button>
    </div>

    <NetworkMap v-if="view === 'map' && hosts.length" :hosts="hosts" :matching="shown" @inspect="inspect" />
    <div v-else-if="shown.length" data-testid="network-hosts" class="network-groups">
      <section v-for="group in groups" :key="group.id" :aria-labelledby="`network-group-${group.id}`" :data-group="group.id">
      <h3 :id="`network-group-${group.id}`" class="group-title">{{ t(`net.group.${group.id}` as Key) }} <span>{{ group.hosts.length }}</span></h3>
      <ul class="hosts">
      <li v-for="h in group.hosts" :key="h.address" class="host" :data-kind="deviceIdentity(h).kind">
        <NetworkDeviceIcon :host="h" />
        <div class="host-text">
          <span class="host-name">{{ h.kind === 'this' ? kindLabel('this') : hostTitle(h) }}</span>
          <span class="meta">{{ about(h) }}</span>
          <span v-if="h.console" class="now" :data-state="h.console.state" data-testid="console-status">
            <Icon :name="h.console.state === 'standby' ? 'mdi:power-sleep' : h.console.playing || h.console.in_game ? 'mdi:controller' : 'mdi:power'" :size="14" />{{ consoleStatus(h) }}
          </span>
          <span class="addr">
            <span v-for="address in h.addresses" :key="address">{{ address }}</span>
            <span v-if="h.hostname && h.hostname !== hostTitle(h)">{{ h.hostname }}</span>
            <span v-if="h.mac">{{ h.mac }}</span>
            <span v-if="h.network" class="pill">{{ t(h.network.evidence === 'mac' ? 'net.network_possible_container' : `net.network_${h.network.kind}` as Key) }}<template v-if="h.network.interface"> · {{ h.network.interface }}</template></span>
            <span v-else-if="h.private_mac" class="pill" :title="t('net.private_hint')">{{ t('net.private') }}</span>
          </span>
          <span v-if="serviceLabels(h).length || h.plugins?.length" class="chips">
            <span v-for="s in serviceLabels(h)" :key="s" class="chip">{{ s }}</span>
            <template v-for="id in h.plugins ?? []" :key="id">
              <span v-if="installedIds.has(id)" class="chip chip-plugin" :title="t('net.plugin_on')"><Icon name="check" :size="13" />{{ pluginName(id) }}</span>
              <button v-else v-busy="opening?.(id)" type="button" class="chip chip-plugin chip-add" :title="t('net.plugin_add')" @click="emit('review', id)"><Icon name="plus" :size="13" />{{ pluginName(id) }}</button>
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
      </section>
    </div>
    <p v-else-if="hosts.length" class="meta none">{{ t('net.no_results') }}</p>
    <p v-else class="meta none">{{ network.scanning ? t('net.scanning') : t('net.not_yet') }}</p>
    <DeviceInspector :host="inspecting" @close="inspecting = null" />
  </section>
</template>

<style scoped>
.filter-summary { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 16px; margin: 0 0 12px; }
.network-groups { display: grid; gap: 20px; }
.group-title { display: flex; gap: 8px; align-items: center; margin: 0 0 8px; font-size: var(--t-s); }
.group-title span { color: var(--ink-muted); font-weight: 500; }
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
.net-acts { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 12px; }
.seg { display: inline-flex; gap: 2px; padding: 3px; border-radius: var(--radius-pill); border: var(--outline); background: var(--surface); }
.seg button { display: inline-flex; align-items: center; gap: 6px; min-height: 32px; padding: 0 12px; border-radius: var(--radius-pill); font-size: var(--t-s); font-weight: var(--weight-strong); color: var(--ink-muted); }
.seg button:hover { color: var(--ink); }
.seg button[aria-checked='true'] { background: var(--chosen); color: var(--chosen-ink); }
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
  border-radius: var(--radius-pill);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  color: var(--ink-muted);
  background: var(--surface);
  border: 1px solid var(--line);
}
.fchip[aria-pressed='true'] {
  background: var(--chosen);
  color: var(--chosen-ink);
  border-color: var(--chosen);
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
.host-text {
  display: grid;
  gap: 3px;
  min-width: 0;
  flex: 1;
}
.host-name {
  font-weight: var(--weight-strong);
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
  border-radius: var(--radius-pill);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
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
  border-radius: var(--radius-pill);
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
  border-radius: var(--radius-pill);
  font-size: var(--t-xs);
  font-weight: var(--weight-label);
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
