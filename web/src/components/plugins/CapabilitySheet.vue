<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Sheet from '../Sheet.vue'
import Icon from '../Icon.vue'
import ProvenanceBlock from './ProvenanceBlock.vue'
import PluginVersion from './PluginVersion.vue'
import ConfigForm from './ConfigForm.vue'
import NewPip from '@/components/NewPip.vue'
import { usePlugins } from '@/stores/plugins'
import { capabilityInfo, grantKey, riskOf, trustTier, type ConsentDiff, type InstalledPlugin, type RegistryPlugin, type Risk } from '@/plugins/types'
import { locale, t, type Key } from '@/i18n'

const props = defineProps<{
  plugin: RegistryPlugin | InstalledPlugin | null
  mode: 'install' | 'edit'
  /** For an upgrade that widens what was approved: what changed (shown first, must be acknowledged). */
  diff?: ConsentDiff | null
}>()
const emit = defineEmits<{ close: []; confirm: [grants: string[]]; config: [config: Record<string, unknown>] }>()

const granted = ref<Set<string>>(new Set())
const acknowledged = ref(false)

watch(
  () => props.plugin,
  (p) => {
    acknowledged.value = false
    if (!p) return
    granted.value = new Set('grants' in p ? p.grants : p.capabilities.map(grantKey))
  },
  { immediate: true },
)

const caps = computed(() =>
  (props.plugin?.capabilities ?? []).map((c) => {
    const info = capabilityInfo(c.id)
    const risk: Risk = riskOf(c)
    return { ...c, key: grantKey(c), info, risk, unscoped: !c.scope?.length }
  }),
)
const consent = computed(() => props.plugin?.consent)
const store = usePlugins()
/** Where Runewatt heard this plugin's devices on the network, for its address fields. */
const foundAddresses = computed(() => {
  const id = props.plugin && ('plugin_id' in props.plugin ? props.plugin.plugin_id : props.plugin.id)
  const f = store.discovered?.found.find((x) => x.plugin_id === id)
  const ip = (d: { via: string; address?: string }) => (d.via === 'usb' || d.via === 'ble' ? undefined : d.address)
  return [...new Set((f?.devices ?? []).map(ip).filter((a): a is string => !!a))]
})
const sensitive = computed(() => consent.value?.entity_domains.filter((d) => d.sensitive).map((d) => d.domain) ?? [])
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
    sensitive.value.length > 0 ||
    !!consent.value?.allow_insecure_http ||
    !!props.diff,
)
const ackText = computed(() => {
  if (props.diff) return t('cps.ack_diff')
  const gh = props.plugin?.provenance.github_repo
  if (!trusted.value && gh) return t('cps.ack_gh', { repo: gh })
  if (!trusted.value) return t(isTheme.value ? 'cps.ack_theme' : 'cps.ack_plugin')
  if (sensitive.value.length) return t('cps.ack_sensitive', { list: sensitive.value.join(', ') })
  return t('cps.ack_control')
})
const count = computed(() => caps.value.filter((c) => granted.value.has(c.key)).length)
const oneDecimal = (n: number) => n.toLocaleString(locale.value, { minimumFractionDigits: 1, maximumFractionDigits: 1 })
const mb = (b: number) => `${oneDecimal(b / 1024 / 1024)} MB`
const languageNames = (tags: string[]) => {
  const names = new Intl.DisplayNames([locale.value, 'en'], { type: 'language' })
  return tags.map((tag) => names.of(tag) ?? tag).join(', ')
}
const riskLabel: Record<Risk, Key> = { low: 'cps.r_low', medium: 'cps.r_medium', high: 'cps.r_high' }

function toggle(id: string, optional?: boolean) {
  if (!optional) return
  const next = new Set(granted.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  granted.value = next
}
</script>

<template>
  <Sheet :open="!!plugin" labelledby="cap-title" width="560px" @close="emit('close')">
    <div v-if="plugin" :id="`feature-plugin-${plugin.id}`" tabindex="-1" class="cap">
      <div class="top">
        <div>
          <div class="title-row">
            <h2 id="cap-title">{{ t(mode === 'install' ? 'cps.install_q' : 'cps.perms_of', { name: plugin.name }) }}</h2>
            <PluginVersion :version="plugin.version" />
          </div>
          <p class="sub">{{ mb(plugin.size_bytes) }}</p>
        </div>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>

      <p class="summary">{{ plugin.summary }}</p>

      <ProvenanceBlock :provenance="plugin.provenance" />

      <section v-if="diff" class="diff" aria-labelledby="diff-h">
        <h3 id="diff-h">{{ t('cps.diff_h') }}</h3>
        <ul>
          <li v-for="line in diff.summary" :key="line">{{ line }}</li>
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
        <h3 id="perm-h">{{ t('cps.asking') }}</h3>
        <ul class="perms">
          <li v-for="c in caps" :key="c.key" class="perm" :data-risk="c.risk">
            <label class="perm-row">
              <input
                type="checkbox"
                class="check"
                :checked="granted.has(c.key)"
                :disabled="!c.optional"
                @change="toggle(c.key, c.optional)"
              />
              <span class="perm-body">
                <span class="perm-title">
                  {{ c.info.title }}
                  <span class="pill" :class="{ 'pill-danger': c.risk === 'high', 'pill-warn': c.risk === 'medium' }">{{ t(riskLabel[c.risk]) }}</span>
                  <span v-if="c.optional" class="pill">{{ t('cps.optional') }}</span>
                  <span v-else class="pill">{{ t('cps.required') }}</span>
                </span>
                <span class="perm-desc">{{ c.info.describe(c.scope) }}</span>
                <span class="why"><span class="why-k">{{ t('cps.why') }}</span> {{ c.justification }}</span>
              </span>
            </label>
          </li>
        </ul>
      </section>

      <section v-if="consent && !isTheme" aria-labelledby="scope-h">
        <h3 id="scope-h">{{ t('cps.adds_h') }}</h3>
        <dl class="scope">
          <template v-if="consent.entity_domains.length">
            <dt>{{ t('cps.creates') }}</dt>
            <dd>
              <span v-for="d in consent.entity_domains" :key="d.domain" class="pill" :class="{ 'pill-danger': d.sensitive }">
                {{ d.domain }}<template v-if="d.sensitive"> {{ t('cps.sensitive_tag') }}</template>
              </span>
              <span v-if="sensitive.length" class="scope-note">
                {{ t('cps.sensitive_devices') }}
              </span>
            </dd>
          </template>
          <template v-else>
            <dt>{{ t('cps.creates') }}</dt>
            <dd>{{ t('cps.no_devices') }}</dd>
          </template>
          <dt>{{ t('cps.namespace') }}</dt>
          <dd><code v-for="d in consent.domains" :key="d">{{ d }}</code></dd>
          <template v-if="consent.network_allow.length">
            <dt>{{ t('cps.internet') }}</dt>
            <dd>
              <code v-for="h in consent.network_allow" :key="h">{{ h }}</code>
              <span v-if="consent.allow_insecure_http" class="pill pill-danger">{{ t('cps.insecure') }}</span>
            </dd>
          </template>
          <dt>{{ t('cps.req_limits') }}</dt>
          <dd>{{ t('cps.limits_v', { mem: consent.memory_mb.toLocaleString(locale), storage: (Math.round((consent.storage_kb / 1024) * 10) / 10).toLocaleString(locale) }) }}</dd>
          <template v-if="consent.memory_mb > 64 || consent.storage_kb > 16384">
            <dt>{{ t('cps.large') }}</dt><dd class="pill pill-warn">{{ t('cps.large_p') }}</dd>
          </template>
          <template v-if="consent.ui_pages?.length"><dt>{{ t('cps.interfaces') }}</dt><dd><section v-for="p in consent.ui_pages" :key="p.title"><strong>{{p.title}}</strong><p>{{ t('cps.ui_reads') }}</p><p>{{ t('cps.ui_actions') }}</p><ul><li v-for="service in p.services" :key="service"><code>{{service}}</code></li></ul></section><p class="hint">{{ t('cps.ui_note') }}</p></dd></template>
          <template v-if="consent.config_fields?.length">
            <dt>{{ t('cps.config') }}</dt>
            <dd>
              <span class="scope-note">{{ t('cps.config_note') }}</span>
              <span v-for="f in consent.config_fields" :key="f.name" class="pill">{{ f.title || f.name }}<template v-if="f.required"> {{ t('cps.required_tag') }}</template></span>
            </dd>
          </template>
          <template v-if="(plugin.languages?.length ?? 0) > 1">
            <dt>{{ t('cps.languages') }}<NewPip id="plugins-your-language" /></dt>
            <dd>{{ languageNames(plugin.languages ?? []) }}</dd>
          </template>
        </dl>
      </section>

      <section v-if="mode === 'edit' && plugin.config_schema?.properties" aria-labelledby="cfg-h">
        <h3 id="cfg-h">{{ t('nav.settings') }}<NewPip id="plugin-settings" /></h3>
        <ConfigForm :schema="plugin.config_schema" :value="'config' in plugin ? plugin.config ?? {} : {}"
          :secrets="'config_secrets' in plugin ? plugin.config_secrets : undefined" :found="foundAddresses"
          @save="(c) => emit('config', c)" />
      </section>

      <div v-if="!isTheme" class="sandbox">
        <Icon name="shield" :size="20" />
        <p>{{ t('cps.sandbox') }}</p>
      </div>

      <label v-if="needsAck" class="ack">
        <input v-model="acknowledged" type="checkbox" class="check" />
        <span>{{ ackText }}</span>
      </label>

      <footer class="foot">
        <button class="btn btn-ghost" type="button" @click="emit('close')">{{ t('gen.cancel') }}</button>
        <button class="btn btn-primary" type="button" :disabled="needsAck && !acknowledged" @click="emit('confirm', [...granted])">
          {{ isTheme ? t('cps.install_pack') : mode === 'install' ? t('cps.install_with', { count }) : t('cps.save') }}
        </button>
      </footer>
    </div>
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
  border-radius: 50%;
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
  border-radius: 50%;
}
.pk-name {
  font-weight: 700;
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
  border-radius: 99px;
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
.note {
  display: flex;
  gap: 10px;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.scope {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 8px 14px;
  margin: 10px 0 0;
  font-size: var(--t-s);
}
.scope dt {
  font-weight: 700;
  color: var(--ink-muted);
}
.scope dd {
  margin: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
}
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
}
.top {
  display: flex;
  justify-content: space-between;
  gap: 12px;
}
.title-row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
.top h2 {
  font-size: var(--t-2xl);
  font-stretch: 85%;
}
.sub {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin-top: 4px;
}
.summary {
  font-size: var(--t-m);
}
h3 {
  font-size: var(--t-m);
  margin-bottom: 10px;
}
.perms {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 8px;
}
.perm {
  border-radius: var(--radius-m);
  background: var(--surface);
  border: var(--outline);
  border-left: 4px solid var(--on);
}
.perm[data-risk='medium'] {
  border-left-color: var(--warn);
}
.perm[data-risk='high'] {
  border-left-color: var(--danger);
}
.perm-row {
  display: flex;
  gap: 12px;
  padding: 12px 14px;
  cursor: pointer;
}
.check {
  width: 20px;
  height: 20px;
  margin-top: 2px;
  accent-color: var(--accent);
  flex: none;
}
.perm-body {
  display: grid;
  gap: 3px;
}
.perm-title {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  font-weight: 700;
}
.perm-desc {
  font-size: var(--t-s);
}
.why {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.why-k {
  font-weight: 700;
}
.sandbox {
  display: flex;
  gap: 12px;
  padding: 14px;
  border-radius: var(--radius-m);
  background: var(--accent-soft);
  font-size: var(--t-s);
}
.sandbox .icon {
  color: var(--accent);
  margin-top: 2px;
}
.ack {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  font-size: var(--t-s);
  font-weight: 700;
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--danger-soft);
}
.foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  position: sticky;
  bottom: -18px;
  padding: 12px 0 18px;
  margin-bottom: -18px;
  background: linear-gradient(to bottom, transparent, var(--bg) 30%);
}
</style>
