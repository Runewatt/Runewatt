<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Sheet from '../Sheet.vue'
import Icon from '../Icon.vue'
import ProvenanceBlock from './ProvenanceBlock.vue'
import PluginVersion from './PluginVersion.vue'
import PluginStatsLine from './PluginStatsLine.vue'
import PermissionChoices from './PermissionChoices.vue'
import ConfigForm from './ConfigForm.vue'
import SetupPanel from './SetupPanel.vue'
import NewPip from '@/components/NewPip.vue'
import { usePlugins } from '@/stores/plugins'
import { setupNote } from '@/plugins/errorText'
import { capabilityInfo, diffRequest, grantKey, riskOf, trustTier, type ConsentDiff, type InstalledPlugin, type RegistryPlugin, type Risk } from '@/plugins/types'
import { locale, t, type Key } from '@/i18n'
import { vBusy } from '@/composables/busy'

const props = defineProps<{
  plugin: RegistryPlugin | InstalledPlugin | null
  mode: 'install' | 'edit'
  /** For an upgrade that widens what was approved: what changed (shown first, must be acknowledged). */
  diff?: ConsentDiff | null
  /** Reviewing an update of an installed plugin: the version it replaces and the grants to start from. */
  upgrade?: { from: string; grants: string[] } | null
  /** The confirm button's work (install, update, saving permissions) is under way on the server. */
  busy?: boolean
}>()
/** `save`: the one Save of an installed plugin's sheet, with whatever changed (null: unchanged). */
const emit = defineEmits<{ close: []; confirm: [grants: string[]]; save: [changes: { grants: string[] | null; config: Record<string, unknown> | null }]; later: [] }>()

const granted = ref<Set<string>>(new Set())
const acknowledged = ref(false)
const packageDetails = ref<HTMLDetailsElement | null>(null)
const resourceLimits = ref<HTMLElement | null>(null)

watch(
  () => [props.plugin, props.upgrade] as const,
  ([p, upgrade]) => {
    acknowledged.value = false
    if (!p) return
    granted.value = new Set(upgrade ? upgrade.grants : 'grants' in p ? p.grants : p.capabilities.map(grantKey))
  },
  { immediate: true },
)

// One Save for an installed plugin: its settings form (on its own or in the setup panel) and
// its permissions are saved together, and only what changed is sent.
const cfgForm = ref<InstanceType<typeof ConfigForm> | null>(null)
const setupPanel = ref<InstanceType<typeof SetupPanel> | null>(null)
const form = computed(() => cfgForm.value ?? setupPanel.value?.form ?? null)
const key = (grants: Iterable<string>) => [...grants].sort().join('\n')
const grantsChanged = computed(() => props.mode === 'edit' && !!props.plugin && 'grants' in props.plugin && key(granted.value) !== key(props.plugin.grants))
const configChanged = computed(() => props.mode === 'edit' && !!form.value?.dirty)
const changed = computed(() => grantsChanged.value || configChanged.value)
function save() {
  emit('save', { grants: grantsChanged.value ? [...granted.value] : null, config: configChanged.value && form.value ? form.value.collect() : null })
}

const RISK_LABEL: Record<Risk, Key> = { low: 'cps.r_low', medium: 'cps.r_medium', high: 'cps.r_high' }
/** What an update newly asks for, in words, each with its risk. */
const newCaps = computed(() =>
  (props.diff?.new_capabilities ?? []).map((c) => {
    const req = diffRequest(c)
    const info = capabilityInfo(req.id)
    return { key: c.capability, title: info.title, text: info.describe(req.scope), risk: riskOf(req), why: c.justification }
  }),
)
/** The rest of what changed (hosts, plain HTTP, entity types, limits, signer), as the server says it. */
const otherChanges = computed(() => (props.diff?.summary ?? []).filter((line) => !newCaps.value.length || !line.startsWith('new capability ')))

// A plugin without a setup step that said, when it started, what it waits for.
const waiting = computed(() => {
  const p = props.plugin
  if (props.mode !== 'edit' || !p || !('plugin_id' in p) || p.setup || !p.needs_setup || !p.last_error) return null
  return setupNote(p.last_error)
})
const caps = computed(() => (props.plugin?.capabilities ?? []).map(c => ({ ...c, key: grantKey(c), risk: riskOf(c) })))
const consent = computed(() => props.plugin?.consent)
const connectionLabel = (host: string) => /^\{config\.[a-zA-Z0-9_]+\}$/.test(host) ? t('cps.configured_server') : host
const store = usePlugins()
/** Where Runewatt heard this plugin's devices on the network, for its address fields. */
const foundAddresses = computed(() => {
  const id = props.plugin && ('plugin_id' in props.plugin ? props.plugin.plugin_id : props.plugin.id)
  const f = store.discovered?.found.find((x) => x.plugin_id === id)
  const ip = (d: { via: string; address?: string }) => (d.via === 'usb' || d.via === 'ble' ? undefined : d.address)
  return [...new Set((f?.devices ?? []).map(ip).filter((a): a is string => !!a))]
})
const trusted = computed(() => {
  const tier = props.plugin ? trustTier(props.plugin.provenance) : 'sideloaded'
  return tier === 'verified' || tier === 'repo' || tier === 'signed'
})
const isTheme = computed(() => props.plugin?.kind === 'theme' || props.plugin?.category === 'theme')
const pack = computed(() => props.plugin?.theme_pack ?? null)
const sensitiveActions = computed(() => pack.value?.actions.filter((a) => a.sensitive) ?? [])
const needsAck = computed(
  () =>
    caps.value.some((c) => c.risk === 'high' && granted.value.has(c.key)) ||
    !trusted.value ||
    !!consent.value?.allow_insecure_http ||
    !!props.diff,
)
const ackText = computed(() => {
  if (props.diff) return t('cps.ack_diff')
  const gh = props.plugin?.provenance.github_repo
  if (!trusted.value && gh) return t('cps.ack_gh', { repo: gh })
  if (!trusted.value) return t(isTheme.value ? 'cps.ack_theme' : 'cps.ack_plugin')
  return t('cps.ack_control')
})
const largeResources = computed(() => !!consent.value && (consent.value.memory_mb > 64 || consent.value.storage_kb > 16384))
const oneDecimal = (n: number) => n.toLocaleString(locale.value, { minimumFractionDigits: 1, maximumFractionDigits: 1 })
const mb = (b: number) => `${oneDecimal(b / 1024 / 1024)} MB`
const languageNames = (tags: string[]) => {
  const names = new Intl.DisplayNames([locale.value, 'en'], { type: 'language' })
  return tags.map((tag) => names.of(tag) ?? tag).join(', ')
}

function toggle(id: string, optional?: boolean) {
  if (!optional) return
  const next = new Set(granted.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  granted.value = next
}

function inspectLimits() {
  if (!packageDetails.value) return
  packageDetails.value.open = true
  resourceLimits.value?.focus()
}
</script>

<template>
  <Sheet :open="!!plugin" labelledby="cap-title" width="560px" @close="emit('close')">
    <div v-if="plugin" :key="plugin.id" :id="`feature-plugin-${plugin.id}`" tabindex="-1" class="cap">
      <div class="top">
        <div>
          <div class="title-row">
            <h2 v-if="upgrade" id="cap-title">{{ t('cps.update_q', { name: plugin.name, from: upgrade.from, to: plugin.version }) }}</h2>
            <h2 v-else id="cap-title">{{ t(mode === 'install' ? 'cps.install_q' : plugin.setup || waiting ? 'setup.manage' : 'cps.perms_of', { name: plugin.name }) }}</h2>
            <PluginVersion :version="plugin.version" />
          </div>
        </div>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>

      <p class="summary">{{ plugin.summary }}</p>

      <p v-if="waiting" class="waiting" role="status" data-testid="setup-waiting"><Icon name="sliders" :size="18" /><span><strong>{{ t('setup.needs_setup') }}.</strong> {{ waiting }}</span><NewPip id="plugin-needs-setup" /></p>

      <SetupPanel v-if="mode === 'edit' && 'plugin_id' in plugin && plugin.setup" :key="plugin.plugin_id" ref="setupPanel" :plugin="plugin" :found="foundAddresses" />

      <ProvenanceBlock :provenance="plugin.provenance" :source="plugin.source" :similar-to="plugin.similar_to" :same-id-as="plugin.same_id_as" />
      <div v-if="plugin.stats" class="stats-row"><PluginStatsLine :stats="plugin.stats" /><NewPip v-if="plugin.source" id="community-plugins" /></div>

      <section v-if="diff" class="diff" aria-labelledby="diff-h" data-testid="update-diff">
        <h3 id="diff-h">{{ t('cps.diff_h') }}</h3>
        <ul v-if="newCaps.length" class="diff-caps">
          <li v-for="c in newCaps" :key="c.key" :data-risk="c.risk" :data-grant="c.key">
            <span class="dc-title">{{ c.title }} <span class="risk" :class="c.risk">{{ t(RISK_LABEL[c.risk]) }}</span></span>
            <span class="dc-text">{{ c.text }}</span>
            <span v-if="c.why" class="dc-why">{{ t('cps.diff_why', { why: c.why }) }}</span>
          </li>
        </ul>
        <ul v-if="otherChanges.length" class="diff-other">
          <li v-for="line in otherChanges" :key="line">{{ line }}</li>
        </ul>
      </section>

      <section v-if="plugin.listing_only" class="note">
        <Icon name="alert" :size="18" />
        <p>{{ t('cps.listing') }}</p>
      </section>

      <template v-if="isTheme">
        <section class="appearance" aria-labelledby="ap-h">
          <span class="ap-icon"><Icon name="brush" :size="22" /></span>
          <div>
            <h3 id="ap-h">{{ t('cps.ap_h') }}</h3>
            <p>{{ t('cps.ap_p') }}</p>
          </div>
        </section>
        <section v-if="pack" aria-labelledby="pk-h">
          <h3 id="pk-h">{{ t('cps.inside') }}</h3>
          <ul class="pk-themes">
            <li v-for="th in pack.themes" :key="th.id" :style="{ background: th.palette?.bg, color: th.palette?.ink }">
              <span class="pk-dot" :style="{ background: th.palette?.accent }"></span>
              <span class="pk-name">{{ th.name }}</span>
              <span class="pk-scheme">{{ t(th.scheme === 'dark' ? 'cps.dark_theme' : 'cps.light_theme') }}</span>
            </li>
          </ul>
          <p v-if="pack.templates.length" class="pk-tpl">
            {{ t('cps.templates', { count: pack.templates.length, list: pack.templates.map((tp) => tp.title).join(', ') }) }}
            {{ t('cps.templates_idle') }}
          </p>
          <div v-if="pack.actions.length" class="pk-actions">
            <span>{{ t('cps.calls') }}</span>
            <code v-for="a in pack.actions" :key="a.service" :class="{ danger: a.sensitive }">{{ a.service }}<template v-if="a.sensitive"> {{ t('cps.asks_first') }}</template></code>
          </div>
          <p v-if="sensitiveActions.length" class="scope-note">{{ t('cps.sensitive_note') }}</p>
        </section>
      </template>

      <section v-else aria-labelledby="perm-h">
        <h3 id="perm-h">{{ t('cps.access') }}</h3>
        <PermissionChoices v-if="plugin.capabilities.length" :requests="plugin.capabilities" :granted="granted" @toggle="toggle" />
        <p v-else class="hint">{{ t('cps.no_access') }}</p>
      </section>

      <section v-if="consent && !isTheme && (consent.network_allow.length || consent.allow_insecure_http)" class="connections" aria-labelledby="connections-h">
        <h3 id="connections-h">{{ t('cps.connections') }}</h3>
        <ul v-if="consent.network_allow.length" class="destinations">
          <li v-for="host in consent.network_allow" :key="host"><code>{{ connectionLabel(host) }}</code></li>
        </ul>
        <p v-if="consent.allow_insecure_http" class="exception">{{ t('cps.insecure_notice') }}</p>
      </section>

      <div v-if="largeResources && !isTheme" class="resource-notice">
        <p>{{ t('cps.resources_notice') }}</p>
        <button type="button" class="text-action" @click="inspectLimits">{{ t('cps.inspect_limits') }}</button>
      </div>

      <details v-if="mode === 'install' && consent?.config_fields?.length && !isTheme" class="disclosure setup-details">
        <summary>{{ t('cps.setup_after') }}</summary>
        <p class="hint">{{ t('cps.setup_hint') }}</p>
        <ul class="setup-fields">
          <li v-for="f in consent.config_fields" :key="f.name">{{ f.title || f.name }}<span v-if="f.required" class="hint"> {{ t('cps.required_tag') }}</span></li>
        </ul>
        <p class="hint">{{ t('cps.config_note') }}</p>
      </details>

      <details ref="packageDetails" class="disclosure package-details">
        <summary>{{ t('cps.details') }}<span v-if="consent && !isTheme" class="disclosure-hint">{{ t('cps.details_hint') }}</span></summary>
        <dl class="scope">
          <dt>{{ t('cps.package') }}</dt><dd><code>{{ plugin.id }}</code></dd>
          <dt>{{ t('cps.download') }}</dt><dd>{{ mb(plugin.size_bytes) }}</dd>
          <template v-if="consent && !isTheme">
          <template v-if="consent.entity_domains.length">
            <dt>{{ t('cps.creates') }}</dt>
            <dd>
              <span v-for="d in consent.entity_domains" :key="d.domain" class="pill">
                {{ d.domain }}
              </span>
            </dd>
          </template>
          <template v-else>
            <dt>{{ t('cps.creates') }}</dt>
            <dd>{{ t('cps.no_devices') }}</dd>
          </template>
          <dt>{{ t('cps.namespace') }}</dt>
          <dd><code v-for="d in consent.domains" :key="d">{{ d }}</code></dd>
          <dt ref="resourceLimits" tabindex="-1" class="resource-limits">{{ t('cps.req_limits') }}</dt>
          <dd>{{ t('cps.limits_v', { mem: consent.memory_mb.toLocaleString(locale), storage: (Math.round((consent.storage_kb / 1024) * 10) / 10).toLocaleString(locale) }) }}</dd>
          <template v-if="consent.ui_pages?.length"><dt>{{ t('cps.interfaces') }}</dt><dd><section v-for="p in consent.ui_pages" :key="p.title"><strong>{{p.title}}</strong><p>{{ t('cps.ui_reads') }}</p><p>{{ t('cps.ui_actions') }}</p><ul><li v-for="service in p.services" :key="service"><code>{{service}}</code></li></ul></section><p class="hint">{{ t('cps.ui_note') }}</p></dd></template>
          </template>
          <template v-if="(plugin.languages?.length ?? 0) > 1">
            <dt>{{ t('cps.languages') }}</dt>
            <dd>{{ languageNames(plugin.languages ?? []) }}</dd>
          </template>
        </dl>
      </details>

      <section v-if="mode === 'edit' && !plugin.setup && plugin.config_schema?.properties" aria-labelledby="cfg-h">
        <h3 id="cfg-h">{{ t('nav.settings') }}</h3>
        <ConfigForm ref="cfgForm" bare :schema="plugin.config_schema" :value="'config' in plugin ? plugin.config ?? {} : {}"
          :secrets="'config_secrets' in plugin ? plugin.config_secrets : undefined" :found="foundAddresses"
          @save="changed && save()" />
      </section>

    </div>
    <template v-if="plugin" #footer>
      <footer class="foot">
        <label v-if="needsAck" class="ack">
          <input v-model="acknowledged" type="checkbox" class="check" />
          <span>{{ ackText }}</span>
        </label>
        <div class="foot-actions">
        <button v-if="upgrade" class="btn btn-ghost" type="button" data-testid="update-later" :disabled="busy" @click="emit('later')">{{ t('cps.not_now') }}</button>
        <button v-else class="btn btn-ghost" type="button" @click="emit('close')">{{ t(mode === 'edit' && !changed ? 'dr.close' : 'gen.cancel') }}</button>
        <button v-if="mode === 'edit'" v-busy="busy" class="btn btn-primary" type="button" data-testid="sheet-confirm"
          :disabled="!busy && (!changed || (configChanged && !form?.valid) || (needsAck && !acknowledged))" @click="save">{{ t('gen.save') }}</button>
        <button v-else v-busy="busy" class="btn btn-primary" type="button" data-testid="sheet-confirm" :disabled="needsAck && !acknowledged" @click="emit('confirm', [...granted])">
          {{ upgrade && diff ? t('cps.approve_update') : diff || upgrade ? t('cps.update') : isTheme ? t('cps.install_pack') : t('cps.install') }}
        </button>
        </div>
      </footer>
    </template>
  </Sheet>
</template>

<style scoped>
.appearance {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: 14px;
  align-items: start;
  padding: 16px;
  border-radius: var(--radius-m);
  background: color-mix(in oklab, var(--on) 12%, var(--surface));
}
.appearance h3 {
  margin-bottom: 4px;
}
.appearance p {
  color: var(--ink-muted);
  font-size: var(--t-s);
  line-height: 1.5;
}
.ap-icon {
  display: grid;
  place-items: center;
  width: 42px;
  height: 42px;
  border-radius: var(--radius-dot);
  background: var(--on);
  color: var(--surface-solid);
}
.pk-themes {
  list-style: none;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(160px, 1fr));
  gap: 8px;
  margin: 8px 0 12px;
}
.pk-themes li {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: 2px 10px;
  align-items: center;
  padding: 12px;
  border-radius: var(--radius-m);
  box-shadow: inset 0 0 0 1px color-mix(in oklab, currentColor 16%, transparent);
}
.pk-dot {
  grid-row: span 2;
  width: 22px;
  height: 22px;
  border-radius: var(--radius-dot);
}
.pk-name {
  font-weight: var(--weight-strong);
}
.pk-scheme {
  font-size: var(--t-xs);
  opacity: 0.75;
}
.pk-tpl {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.pk-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
  margin-top: 8px;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.pk-actions code {
  padding: 2px 8px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  color: var(--ink);
}
.pk-actions code.danger {
  background: var(--danger-soft);
  color: var(--danger);
}
.diff {
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
  display: grid;
  gap: 6px;
}
.diff ul {
  margin: 0;
  padding-left: 18px;
  font-size: var(--t-s);
}
.diff .diff-caps {
  list-style: none;
  padding: 0;
  display: grid;
  gap: 8px;
}
.diff-caps li {
  display: grid;
  gap: 2px;
  padding: 8px 10px;
  border-radius: var(--radius-s);
  background: color-mix(in oklab, var(--surface) 70%, transparent);
}
.dc-title {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  font-weight: 650;
  font-size: var(--t-m);
}
.dc-text,
.dc-why {
  overflow-wrap: anywhere;
}
.dc-why {
  color: var(--ink-muted);
}
.risk {
  font-size: var(--t-xs);
  font-weight: 700;
  color: var(--ink-muted);
}
.risk.medium {
  color: var(--warn);
}
.risk.high {
  color: var(--danger);
}
.note {
  display: flex;
  gap: 10px;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.hint { color: var(--ink-muted); font-size: var(--t-s); }
.waiting { display: flex; gap: 10px; align-items: flex-start; margin: 0; padding: 12px 14px; border-left: 3px solid var(--warn); border-radius: 8px; background: color-mix(in srgb, var(--warn) 12%, transparent); font-size: var(--t-s); }
.waiting :deep(svg) { flex: none; margin-top: 1px; color: var(--warn); }
.disclosure { border-top: 1px solid var(--line); padding-top: 16px; min-width: 0; }
.disclosure > summary { cursor: pointer; font-weight: calc(var(--weight-label) + 50); }
.disclosure > summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 4px; border-radius: 4px; }
.disclosure-hint { display: block; margin-top: 3px; color: var(--ink-muted); font-size: var(--t-s); font-weight: 400; }
.disclosure[open] > summary { margin-bottom: 12px; }
.setup-fields { padding-left: 20px; margin: 10px 0; display: grid; gap: 8px; font-size: var(--t-s); }
.destinations { display: flex; flex-wrap: wrap; gap: 6px 12px; padding: 0; margin: 0; list-style: none; font-size: var(--t-s); }
.destinations li { min-width: 0; }
.exception { margin-top: 8px; color: var(--warn); font-size: var(--t-s); }
.resource-notice { border-left: 3px solid var(--warn); padding-left: 12px; font-size: var(--t-s); }
.text-action { padding: 4px 0; border: 0; background: transparent; color: var(--accent); text-decoration: underline; cursor: pointer; font: inherit; }
.scope {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 2fr);
  gap: 8px 14px;
  margin: 10px 0 0;
  font-size: var(--t-s);
}
.scope dt {
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.resource-limits:focus { outline: 2px solid var(--accent); outline-offset: 3px; border-radius: 3px; }
.scope dd {
  margin: 0;
  min-width: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
}
.scope .pill { max-width: 100%; white-space: normal; overflow-wrap: anywhere; }
.scope dd > * { min-width: 0; max-width: 100%; }
.scope code {
  font-size: var(--t-xs);
  padding: 1px 6px;
  border-radius: 6px;
  background: var(--surface);
  border: var(--outline);
}
.scope-note {
  flex-basis: 100%;
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.cap {
  padding: 22px 22px 18px;
  display: grid;
  gap: 20px;
  min-width: 0;
  overflow-wrap: anywhere;
}
.cap > * { min-width: 0; }
.top {
  display: flex;
  justify-content: space-between;
  gap: 12px;
}
.top > div { min-width: 0; }
.top .icon-btn { flex: none; align-self: flex-start; }
.title-row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
.top h2 {
  font-size: var(--t-2xl);
  font-stretch: 85%;
}
.summary {
  font-size: var(--t-m);
}
.stats-row {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-top: -6px;
}
h3 {
  font-size: var(--t-m);
  margin-bottom: 10px;
}
.check {
  width: 20px;
  height: 20px;
  margin-top: 2px;
  accent-color: var(--accent);
  flex: none;
}
.ack {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--danger-soft);
}
.foot {
  display: grid;
  gap: 8px;
  padding: 12px 22px;
  border-top: 1px solid var(--line);
  background: var(--bg);
}
.foot-actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; }
.foot .btn { min-width: 0; max-width: 100%; white-space: normal; }
@media (max-width: 480px) {
  .cap { padding: 18px 16px; }
  .scope { grid-template-columns: minmax(0, 1fr); gap: 4px; }
  .scope dt:not(:first-child) { margin-top: 8px; }
  .foot { padding: 12px 16px; }
}
</style>
