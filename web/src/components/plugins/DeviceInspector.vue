<script setup lang="ts">
// Plugins › Network › Inspect: which common ports a host answers on and what they say, plus a
// brief to paste into an AI agent so it can work the device's protocol out with Runewatt's
// network tools (runewatt/plugins/inspect_device).
import { computed, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import IconPicker from '@/components/IconPicker.vue'
import NetworkDeviceIcon from './NetworkDeviceIcon.vue'
import { deviceIconKey, deviceIdentity } from '@/plugins/deviceIdentity'
import { useNetworkIcons } from '@/stores/networkIcons'
import Sheet from '@/components/Sheet.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import { t } from '@/i18n'
import { useNetwork } from '@/stores/network'
import { agentBrief, hostTitle, kindLabel, serviceLabel } from '@/plugins/network'
import type { Inspection, NetworkHost } from '@/plugins/types'
import { vBusy } from '@/composables/busy'

const props = defineProps<{ host: NetworkHost | null }>()
const emit = defineEmits<{ close: [] }>()
const network = useNetwork()
const icons = useNetworkIcons()
const result = ref<Inspection | null>(null)
const looking = ref(false)
let asked = 0

async function look() {
  const h = props.host
  if (!h) return
  const mine = ++asked
  looking.value = true
  result.value = null
  const r = await network.inspect(h.address)
  if (mine !== asked) return
  result.value = r
  looking.value = false
}

watch(
  () => props.host?.address,
  (a) => {
    if (a) void look()
    else {
      asked++
      result.value = null
      looking.value = false
    }
  },
  { immediate: true },
)

const host = computed(() => result.value?.host ?? props.host)
const identity = computed(() => host.value ? deviceIdentity(host.value) : null)
/** Services with a TXT record worth showing. */
const records = computed(() => (host.value?.services ?? []).filter((s) => s.txt && Object.keys(s.txt).length))
const brief = computed(() => (result.value ? agentBrief(result.value) : ''))
</script>

<template>
  <Sheet :open="!!host" labelledby="inspect-title" width="560px" @close="emit('close')">
    <div v-if="host" class="tray" data-testid="device-inspector">
      <div class="top">
        <NetworkDeviceIcon :host="host" />
        <div class="title">
          <h2 id="inspect-title">{{ hostTitle(host) }}</h2>
          <span class="sub">{{ kindLabel(identity!.kind) }}<template v-if="identity?.product"> · {{ identity.product }}</template> · <span class="mono">{{ host.address }}</span></span>
        </div>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>
      <p class="hint">{{ t('net.inspect_hint') }}</p>

      <section aria-labelledby="device-icon-h">
        <h3 id="device-icon-h">{{ t('net.device_icon') }}</h3>
        <p v-if="identity?.product" class="hint">{{ t(identity.source === 'name' ? 'net.icon_name_hint' : identity.source === 'service' ? 'net.icon_service_hint' : 'net.icon_model_hint') }}</p>
        <IconPicker :model-value="icons.selected(host) || icons.icon(host)" :label="t('net.device_icon')" :disabled="!icons.ready || icons.saving || !deviceIconKey(host)" @update:model-value="icons.assign(host!, $event)" />
        <p class="hint">{{ t(deviceIconKey(host) ? 'net.icon_account_hint' : 'net.icon_no_identity') }}</p>
      </section>

      <section aria-labelledby="ports-h">
        <div class="sec-head">
          <h3 id="ports-h">{{ t('net.ports') }}</h3>
          <button v-busy="looking" class="btn btn-small" type="button" data-testid="inspect-again" @click="!looking && look()">
            <Icon name="restart" :size="16" />{{ t('net.again') }}
          </button>
        </div>
        <p v-if="looking" class="muted" aria-live="polite"><span class="spin" aria-hidden="true" />{{ t('net.inspecting') }}</p>
        <ul v-else-if="result?.ports.length" class="ports" data-testid="inspect-ports">
          <li v-for="p in result.ports" :key="p.port" class="port">
            <span class="num mono">{{ p.port }}</span>
            <div class="port-text">
              <span class="usually">{{ p.usually }}</span>
              <template v-if="p.http">
                <span class="line">
                  <span class="pill" :data-ok="p.http.status < 400">HTTP {{ p.http.status }}</span>
                  <span v-if="p.http.auth" class="pill pill-lock"><Icon name="mdi:lock" :size="12" />{{ t('net.wants_login') }}</span>
                  <a :href="p.http.url" target="_blank" rel="noopener noreferrer" class="mono url">{{ p.http.url }}</a>
                </span>
                <span v-if="p.http.title" class="said">“{{ p.http.title }}”</span>
                <span v-if="p.http.server" class="muted mono">{{ p.http.server }}</span>
                <span v-if="p.http.location" class="muted mono">→ {{ p.http.location }}</span>
              </template>
              <span v-if="p.greeting" class="greeting mono">{{ p.greeting }}</span>
            </div>
          </li>
        </ul>
        <p v-else-if="result" class="muted">{{ t('net.no_ports') }}</p>
      </section>

      <section v-if="records.length" aria-labelledby="records-h">
        <h3 id="records-h">{{ t('net.records') }}</h3>
        <div v-for="(s, n) in records" :key="n" class="record">
          <span class="usually">{{ serviceLabel(s) ?? s.type }} <span class="muted mono">{{ s.type }}{{ s.port ? `:${s.port}` : '' }}</span></span>
          <dl>
            <template v-for="(v, k) in s.txt" :key="k">
              <dt class="mono">{{ k }}</dt>
              <dd class="mono">{{ v }}</dd>
            </template>
          </dl>
        </div>
      </section>

      <section class="agent" aria-labelledby="agent-h">
        <h3 id="agent-h"><Icon name="mdi:robot-outline" :size="18" />{{ t('net.agent_h') }}</h3>
        <p class="hint">{{ t('net.agent_hint') }}</p>
        <CopyButton v-if="brief" :text="brief" :label="t('net.copy_agent')" primary small data-testid="copy-agent-brief" />
      </section>
    </div>
  </Sheet>
</template>

<style scoped>
.tray {
  display: flex;
  flex-direction: column;
  gap: 16px;
  min-height: 100%;
  padding: 24px;
}
.top {
  display: flex;
  align-items: center;
  gap: 12px;
}
.title {
  display: grid;
  gap: 2px;
  min-width: 0;
}
.title h2 {
  margin: 0;
  font-size: var(--t-xl);
  overflow-wrap: anywhere;
}
.sub,
.muted,
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.hint {
  margin: 0;
  max-width: 62ch;
}
.icon-btn {
  margin-left: auto;
  align-self: flex-start;
  background: none;
  border: 0;
  color: var(--ink-muted);
  cursor: pointer;
}
.mono {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
}
section {
  display: grid;
  gap: 8px;
}
h3 {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 0;
  font-size: var(--t-m);
}
.sec-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.sec-head .btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.ports {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 6px;
}
.port {
  display: flex;
  gap: 12px;
  align-items: flex-start;
  padding: 10px 12px;
  border-radius: var(--radius-m);
  background: var(--surface);
  border: 1.5px solid var(--line);
}
.num {
  flex: none;
  min-width: 4.5ch;
  font-weight: var(--weight-strong);
  font-size: var(--t-m);
  font-variant-numeric: tabular-nums;
}
.port-text {
  display: grid;
  gap: 4px;
  min-width: 0;
  flex: 1;
}
.usually {
  font-weight: var(--weight-strong);
}
.line {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
}
.pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 1px 8px;
  border-radius: var(--radius-pill);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  background: color-mix(in srgb, var(--ink) 8%, transparent);
}
.pill[data-ok='true'] {
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 12%, transparent);
}
.url {
  font-size: var(--t-xs);
  overflow-wrap: anywhere;
}
.said {
  overflow-wrap: anywhere;
}
.greeting {
  font-size: var(--t-xs);
  padding: 6px 8px;
  border-radius: 8px;
  background: color-mix(in srgb, var(--ink) 6%, transparent);
  overflow-wrap: anywhere;
}
.record {
  display: grid;
  gap: 6px;
  padding: 10px 12px;
  border-radius: var(--radius-m);
  border: 1.5px solid var(--line);
}
dl {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 2px 12px;
  margin: 0;
  font-size: var(--t-xs);
}
dt {
  color: var(--ink-muted);
}
dd {
  margin: 0;
  overflow-wrap: anywhere;
}
.agent {
  margin-top: auto;
  padding: 14px;
  border-radius: var(--radius-m);
  background: color-mix(in srgb, var(--accent) 8%, transparent);
}
.agent .copy {
  justify-self: start;
}
.spin {
  display: inline-block;
  width: 12px;
  height: 12px;
  margin-right: 8px;
  vertical-align: -1px;
  border-radius: 50%;
  border: 2px solid var(--line);
  border-top-color: var(--accent);
  animation: spin 0.8s linear infinite;
}
@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}
@media (prefers-reduced-motion: reduce) {
  .spin {
    animation: none;
  }
}
</style>
