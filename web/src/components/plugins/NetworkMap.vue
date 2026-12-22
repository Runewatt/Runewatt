<script setup lang="ts">
// Plugins › Network, as a map: the internet, the router, and everything the last scan found in
// groups below it, wired up (networkMap.ts lays it out). Pointing at a device lights its way to
// the internet; choosing it opens the same closer look as the list.
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import MapArt from '@/art/MapArt.vue'
import { t, type Key } from '@/i18n'
import { useHass } from '@/stores/hass'
import { loadJSON, saveJSON } from '@/utils/storage'
import { mockNetworkFacts } from '@/plugins/mockNetwork'
import { kindLabel } from '@/plugins/network'
import type { NetworkGroup, NetworkRow } from '@/plugins/networkGroups'
import { buildMap, layoutMap, networkFacts, type Box, type MapMode, type MapNode, type MapPanel } from '@/plugins/networkMap'
import type { NetworkHost } from '@/plugins/types'

/** `matching`: the hosts a search or filter leaves; the others stay in place, dimmed. */
const props = defineProps<{ hosts: NetworkRow[]; matching: NetworkRow[] }>()
const emit = defineEmits<{ inspect: [host: NetworkHost] }>()
const hass = useHass()

const KEY = 'runewatt.network_map_by'
const MODES: MapMode[] = ['kind', 'room', 'link']
const picked = ref<MapMode | null>(loadJSON<MapMode | null>(KEY, null))
// Read now and then, not with every state change: a home changes state many times a second, and
// where things are connected rarely.
const read = () => (hass.mode === 'demo' ? mockNetworkFacts() : networkFacts(hass.devices, hass.areas, hass.entities))
const facts = shallowRef(read())
watch(() => [props.hosts, hass.devices, hass.areas, hass.mode, hass.ready], () => { facts.value = read() })
const again = setInterval(() => { facts.value = read() }, 30_000)
/** Until someone picks, by connection when that's known: it says the most about the network. */
const wanted = computed<MapMode>(() => picked.value ?? (facts.value.uplinks.size ? 'link' : 'kind'))
const model = computed(() => buildMap(props.hosts, facts.value, wanted.value))
const modes = computed(() => MODES.filter((m) => m === 'kind' || (m === 'room' ? model.value.roomed : model.value.linked)))
const mode = computed(() => (modes.value.includes(wanted.value) ? wanted.value : 'kind'))
function choose(m: MapMode) {
  picked.value = m
  saveJSON(KEY, m)
}

const wrap = ref<HTMLElement | null>(null)
const canFill = typeof document !== 'undefined' && document.fullscreenEnabled
const filling = ref(false)
const onFill = () => { filling.value = document.fullscreenElement === wrap.value }
function fill() {
  if (filling.value) void document.exitFullscreen()
  else void wrap.value?.requestFullscreen().catch(() => {})
}
const root = ref<HTMLElement | null>(null)
const width = ref(1000)
let watcher: ResizeObserver | undefined
onMounted(() => {
  const measure = () => { if (root.value?.clientWidth) width.value = root.value.clientWidth }
  measure()
  document.addEventListener('fullscreenchange', onFill)
  if (typeof ResizeObserver === 'undefined' || !root.value) return
  watcher = new ResizeObserver(measure)
  watcher.observe(root.value)
})
onBeforeUnmount(() => {
  watcher?.disconnect()
  clearInterval(again)
  document.removeEventListener('fullscreenchange', onFill)
})
const map = computed(() => layoutMap(model.value, width.value))

const shown = computed(() => new Set(props.matching.map((h) => h.address)))
/** Equipment only a plugin told us about can't match a search of the scan, so it dims with one. */
const filtering = computed(() => props.matching.length < props.hosts.length)
const dim = (n: MapNode) => (n.scanned ? !shown.value.has(n.id) : filtering.value)
/** The panel whose wire is lit: the one with the device pointed at. */
const lit = ref<string | null>(null)
const litWire = computed(() => map.value.wires.find((w) => w.panel === lit.value))

const at = (b: Box) => ({ left: `${b.x}px`, top: `${b.y}px`, width: `${b.w}px`, height: `${b.h}px` })
const TONES: Record<NetworkGroup, string> = {
  server: '--accent', computers: '--state-cool', home: '--state-light', entertainment: '--state-motion', personal: '--state-locked',
  infrastructure: '--accent', printers: '--state-heat', virtual: '--state-cool', unknown: '--ink-muted',
}
const ROOM_TONES = ['--state-light', '--state-cool', '--state-motion', '--state-locked', '--state-heat', '--accent']
const ICONS: Record<NetworkGroup, string> = {
  server: 'mdi:server', computers: 'mdi:laptop', home: 'mdi:home-automation', entertainment: 'mdi:television', personal: 'mdi:cellphone',
  infrastructure: 'mdi:lan', printers: 'mdi:printer', virtual: 'mdi:cube-outline', unknown: 'mdi:help-network',
}
const tone = (p: MapPanel, i: number) => ('rest' in p.title ? '--ink-muted' : 'group' in p.title ? TONES[p.title.group] : ROOM_TONES[i % ROOM_TONES.length]!)
const icon = (p: MapPanel) => ('group' in p.title ? ICONS[p.title.group] : 'room' in p.title ? 'mdi:floor-plan' : 'mdi:help-network')
function title(p: MapPanel) {
  if ('group' in p.title) return t(`net.group.${p.title.group}` as Key)
  if ('room' in p.title) return p.title.room
  if ('head' in p.title) return p.title.head
  return t(p.title.rest === 'room' ? 'net.map_rest_room' : 'net.map_rest_link')
}
const isThis = (n: MapNode) => n.host.kind === 'this'
const canOpen = (n: MapNode) => !isThis(n) && n.scanned
const name = (n: MapNode) => (isThis(n) ? kindLabel('this') : n.title)
/** Everything a tile shows, in words. */
function spoken(n: MapNode) {
  return [name(n), n.sub, n.host.address, n.wired === undefined ? '' : t(n.wired ? 'net.map_wired' : 'net.map_wifi'), n.children.length ? t('net.map_behind', { count: n.children.length }) : '']
    .filter(Boolean).join(', ')
}
/** The closer look opens over the page, so out of full screen first: there it would be hidden. */
function inspect(host: NetworkHost) {
  if (filling.value) void document.exitFullscreen()
  emit('inspect', host)
}
function open(n: MapNode) {
  if (canOpen(n)) inspect(n.host)
}
</script>

<template>
  <div ref="wrap" class="map-wrap">
    <div class="by">
      <template v-if="modes.length > 1">
      <span id="net-map-by" class="meta">{{ t('net.map_by') }}</span>
      <div class="seg" role="radiogroup" v-roving aria-labelledby="net-map-by">
        <button v-for="m in modes" :key="m" type="button" role="radio" :aria-checked="mode === m" :data-mode="m" @click="choose(m)">{{ t(`net.map_${m}` as Key) }}</button>
      </div>
      </template>
      <span v-if="model.linked" class="legend meta">
        <span><Icon name="mdi:ethernet" :size="14" />{{ t('net.map_wired') }}</span>
        <span><Icon name="mdi:wifi" :size="14" />{{ t('net.map_wifi') }}</span>
      </span>
      <button v-if="canFill" type="button" class="btn btn-small fill" :aria-pressed="filling" @click="fill"><Icon :name="filling ? 'mdi:fullscreen-exit' : 'mdi:fullscreen'" :size="18" />{{ t('net.map_full') }}</button>
    </div>

    <div ref="root" class="map" role="group" :aria-label="t('net.map')" data-testid="network-map" :style="{ height: `${map.height}px` }" @pointerleave="lit = null">
      <svg class="wires" :width="map.width" :height="map.height" aria-hidden="true" focusable="false">
        <path class="wire up" :d="map.uplink" />
        <path v-for="w in map.wires" :key="w.panel" class="wire" :class="{ guess: w.guess }" :d="w.d" />
        <template v-if="litWire">
          <path class="wire hot" :d="map.uplink" />
          <path class="wire hot" :d="litWire.d" />
        </template>
      </svg>

      <div class="cloud" :style="at(map.cloud)">
        <svg viewBox="0 0 124 70" aria-hidden="true" focusable="false">
          <path d="M34,62 a20,20 0 0 1 -2,-39.9 a26,26 0 0 1 49,-7 a19,19 0 0 1 26,17 a15.2,15.2 0 0 1 -5,29.9 z" />
        </svg>
        <span>{{ t('net.map_internet') }}</span>
      </div>

      <component
        :is="model.gateway && canOpen(model.gateway) ? 'button' : 'div'" class="gateway" :type="model.gateway && canOpen(model.gateway) ? 'button' : undefined" :style="at(map.gateway)"
        :class="{ dim: model.gateway && dim(model.gateway) }" data-testid="map-gateway" @click="model.gateway && open(model.gateway)"
      >
        <span class="art"><MapArt kind="router" :state="{ on: !!model.gateway }" /></span>
        <span class="who">
          <strong>{{ model.gateway?.title ?? t('net.map_router') }}</strong>
          <span class="meta">{{ model.gateway ? model.gateway.sub : t('net.map_no_router') }}</span>
          <span v-if="model.gateway" class="mono">{{ model.gateway.host.address }}</span>
        </span>
      </component>

      <section
        v-for="(p, i) in map.panels" :key="p.panel.id" class="panel" :class="{ lit: lit === p.panel.id }" :data-panel="p.panel.id"
        :style="{ ...at(p), '--tone': `var(${tone(p.panel, i)})` }" :aria-label="title(p.panel)" @pointerenter="lit = p.panel.id" @focusin="lit = p.panel.id"
      >
        <header :style="{ height: `${p.head}px` }" :class="{ tall: p.panel.head }">
          <button v-if="p.panel.head && canOpen(p.panel.head)" type="button" class="head-art" :aria-label="spoken(p.panel.head)" @click="open(p.panel.head)"><MapArt :kind="p.panel.head.art" /></button>
          <span v-else-if="p.panel.head" class="head-art"><MapArt :kind="p.panel.head.art" /></span>
          <span v-else class="badge"><Icon :name="icon(p.panel)" :size="17" /></span>
          <span class="head-text">
            <h3>{{ title(p.panel) }}</h3>
            <span v-if="p.panel.head" class="meta">{{ [p.panel.head.sub, p.panel.through && t('net.map_through', { name: p.panel.through }), p.panel.guess && t('net.map_unknown')].filter(Boolean).join(' · ') }}</span>
          </span>
          <span class="count">{{ p.panel.nodes.length }}</span>
        </header>

        <svg v-if="p.twigs.length" class="twigs" :width="p.w" :height="p.h" aria-hidden="true" focusable="false"><path v-for="d in p.twigs" :key="d" :d="d" /></svg>
        <component
          :is="canOpen(n.node) ? 'button' : 'div'" v-for="n in p.nodes" :key="n.node.id" class="spot" :type="canOpen(n.node) ? 'button' : undefined" :style="at(n)"
          :class="{ dim: dim(n.node), off: !n.node.on }" :aria-label="canOpen(n.node) ? spoken(n.node) : undefined" :title="spoken(n.node)" :data-host="n.node.id" @click="open(n.node)"
        >
          <span class="art"><MapArt :kind="n.node.art" :state="{ on: n.node.on }" /></span>
          <Icon v-if="n.node.wired !== undefined" class="how" :name="n.node.wired ? 'mdi:ethernet' : 'mdi:wifi'" :size="14" />
          <strong>{{ name(n.node) }}</strong>
          <span class="sub">{{ n.node.sub }}</span>
        </component>
        <component
          :is="c.child.host ? 'button' : 'div'" v-for="c in p.children" :key="c.child.id" class="kid" :type="c.child.host ? 'button' : undefined" :style="at(c)" :title="c.child.name"
          :class="{ dim: c.child.host && !shown.has(c.child.id) }" @click="c.child.host && inspect(c.child.host)"
        >
          <span class="art"><MapArt :kind="c.child.art" /></span><span>{{ c.child.name }}</span>
        </component>
      </section>
    </div>
    <p v-if="!model.linked" class="meta hint">{{ t('net.map_link_hint') }}</p>
  </div>
</template>

<style scoped>
.by { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 12px; margin: 0 0 16px; }
.seg { display: inline-flex; padding: 3px; gap: 2px; border-radius: var(--radius-pill); background: var(--surface); border: var(--outline); }
.seg button { min-height: 32px; padding: 0 14px; border-radius: var(--radius-pill); font-size: var(--t-s); font-weight: var(--weight-strong); color: var(--ink-muted); }
.seg button[aria-checked='true'] { background: var(--chosen); color: var(--chosen-ink); }
.legend { display: inline-flex; gap: 14px; }
.fill { display: inline-flex; align-items: center; gap: 6px; margin-left: auto; }
.map-wrap:fullscreen { overflow: auto; padding: 24px; background: var(--bg); color: var(--ink); }
.legend span { display: inline-flex; align-items: center; gap: 5px; }
.meta { color: var(--ink-muted); font-size: var(--t-s); }
.hint { margin: 16px 0 0; max-width: 70ch; }
.map { position: relative; isolation: isolate; }
.wires, .twigs { position: absolute; inset: 0; pointer-events: none; overflow: visible; }
.wires { z-index: -1; }
.wire { fill: none; stroke: color-mix(in oklab, var(--accent) 42%, var(--line)); stroke-width: 3; stroke-linecap: round; }
.wire.guess { stroke-dasharray: 2 9; }
.wire.hot { stroke: var(--accent); stroke-width: 4; stroke-dasharray: 10 8; filter: drop-shadow(0 0 5px color-mix(in oklab, var(--accent) 60%, transparent)); animation: flow 0.9s linear infinite; }
@keyframes flow { to { stroke-dashoffset: -18; } }
.cloud { position: absolute; display: grid; place-items: center; font-weight: var(--weight-strong); font-size: var(--t-s); }
.cloud svg { position: absolute; inset: 0; width: 100%; height: 100%; fill: var(--surface-2); stroke: var(--line); stroke-width: 1.5; }
.cloud span { position: relative; padding-top: 14px; }
.gateway, .panel { position: absolute; border: 1.5px solid var(--line); background: var(--surface); box-shadow: var(--elev-1); }
.gateway { display: flex; align-items: center; gap: 6px; padding: 8px 14px 8px 6px; border-radius: var(--radius-m); text-align: left; border-color: color-mix(in oklab, var(--accent) 55%, var(--line)); }
.gateway .art { width: 104px; height: 78px; flex: none; margin: -6px 0 0; }
.who { display: grid; gap: 2px; min-width: 0; }
.who strong { line-height: 1.2; overflow: hidden; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; }
.mono { font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: var(--t-xs); color: var(--ink-muted); }
.panel { border-radius: var(--radius-m); border-color: color-mix(in oklab, var(--tone) 34%, var(--line)); background: linear-gradient(color-mix(in oklab, var(--tone) 11%, var(--surface)), var(--surface) 120px); }
.panel.lit { border-color: color-mix(in oklab, var(--tone) 75%, var(--line)); }
.panel header { display: flex; align-items: center; gap: 10px; padding: 0 14px; }
.panel h3 { margin: 0; font-size: var(--t-m); line-height: 1.2; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.tall h3 { white-space: normal; }
.tall .meta { line-height: 1.25; }
.head-text { display: grid; gap: 1px; min-width: 0; flex: 1; }
.badge { display: grid; place-items: center; width: 28px; height: 28px; flex: none; border-radius: 9px; color: color-mix(in oklab, var(--tone) 80%, var(--ink)); background: color-mix(in oklab, var(--tone) 20%, transparent); }
.head-art { width: 96px; height: 76px; flex: none; border-radius: var(--radius-s); }
.count { color: var(--ink-muted); font-size: var(--t-s); font-variant-numeric: tabular-nums; }
.spot { position: absolute; display: flex; flex-direction: column; align-items: center; padding: 6px 6px 8px; border-radius: 12px; text-align: center; background: color-mix(in oklab, var(--surface-2) 62%, transparent); border: 1px solid transparent; transition: opacity 0.2s, border-color 0.15s, background 0.15s; }
button.spot { cursor: pointer; }
button.spot:hover, .gateway:is(button):hover { border-color: color-mix(in oklab, var(--tone, var(--accent)) 70%, var(--line)); background: color-mix(in oklab, var(--tone, var(--accent)) 14%, var(--surface-2)); }
.spot .art { width: 86px; height: 64px; flex: none; }
.spot strong, .sub { max-width: 100%; overflow: hidden; }
.spot strong { font-size: var(--t-xs); line-height: 1.2; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow-wrap: anywhere; }
.sub { font-size: 11px; line-height: 1.35; color: var(--ink-muted); white-space: nowrap; text-overflow: ellipsis; }
.how { position: absolute; top: 7px; right: 7px; color: var(--ink-muted); }
.off .art { opacity: 0.6; }
.dim { opacity: 0.25; }
.twigs path { fill: none; stroke: color-mix(in oklab, var(--tone) 60%, var(--line)); stroke-width: 2; }
.kid { position: absolute; display: flex; align-items: center; gap: 6px; padding: 2px 10px 2px 4px; border-radius: 10px; background: var(--surface-2); border: 1px solid color-mix(in oklab, var(--tone) 26%, var(--line)); font-size: var(--t-xs); }
.kid .art { width: 36px; height: 32px; flex: none; }
.kid > span:last-child { overflow: hidden; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; line-height: 1.15; }
button.kid { cursor: pointer; text-align: left; }
button.kid:hover { border-color: var(--tone); }
/* Brighter than on a card: here the drawings are small, and there are many. */
[data-scheme='dark'] .map :deep(.rw-art) {
  --art-hi: color-mix(in oklab, var(--surface-3) 52%, var(--ink) 34%);
  --art-mid: color-mix(in oklab, var(--surface-3) 76%, var(--ink) 20%);
  --art-lo: color-mix(in oklab, var(--surface-3) 88%, var(--bg));
}
@media (prefers-reduced-motion: reduce) { .wire.hot { animation: none; } }
</style>
