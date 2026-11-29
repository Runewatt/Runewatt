<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Sheet from '../Sheet.vue'
import Icon from '../Icon.vue'
import ProvenanceBlock from './ProvenanceBlock.vue'
import ConfigForm from './ConfigForm.vue'
import NewPip from '@/components/NewPip.vue'
import { capabilityInfo, grantKey, riskOf, trustTier, type ConsentDiff, type InstalledPlugin, type RegistryPlugin, type Risk } from '@/plugins/types'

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
const sensitive = computed(() => consent.value?.entity_domains.filter((d) => d.sensitive).map((d) => d.domain) ?? [])
const trusted = computed(() => {
  const t = props.plugin ? trustTier(props.plugin.provenance) : 'sideloaded'
  return t === 'verified' || t === 'repo' || t === 'signed'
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
  if (props.diff) return 'I reviewed what this update adds.'
  const gh = props.plugin?.provenance.github_repo
  if (!trusted.value && gh) return `I trust ${gh}, and it's fine that nobody has checked what this release was built from.`
  if (!trusted.value) return isTheme.value ? 'I understand nobody I trust has vouched for who made this theme pack.' : 'I understand nobody I trust has vouched for who built this plugin.'
  if (sensitive.value.length) return `I understand this plugin will create ${sensitive.value.join(', ')} entities.`
  return 'I understand this plugin can control devices or reach beyond its own scope.'
})
const count = computed(() => caps.value.filter((c) => granted.value.has(c.key)).length)
const mb = (b: number) => `${(b / 1024 / 1024).toFixed(1)} MB`
const languageNames = (tags: string[]) => {
  const names = new Intl.DisplayNames(['en'], { type: 'language' })
  return tags.map((t) => names.of(t) ?? t).join(', ')
}
const riskLabel: Record<Risk, string> = { low: 'Low risk', medium: 'Review', high: 'High risk' }

function toggle(id: string, optional?: boolean) {
  if (!optional && props.mode === 'install') return
  const next = new Set(granted.value)
  if (next.has(id)) next.delete(id)
  else next.add(id)
  granted.value = next
}
</script>

<template>
  <Sheet :open="!!plugin" labelledby="cap-title" width="560px" @close="emit('close')">
    <div v-if="plugin" class="cap">
      <header class="top">
        <div>
          <h2 id="cap-title">{{ mode === 'install' ? `Install ${plugin.name}?` : `${plugin.name} permissions` }}</h2>
          <p class="sub">{{ plugin.publisher }}, version {{ plugin.version }}, {{ mb(plugin.size_bytes) }}</p>
        </div>
        <button class="icon-btn" type="button" aria-label="Close" @click="emit('close')"><Icon name="close" /></button>
      </header>

      <p class="summary">{{ plugin.summary }}</p>

      <ProvenanceBlock :provenance="plugin.provenance" />

      <section v-if="diff" class="diff" aria-labelledby="diff-h">
        <h3 id="diff-h">This update asks for more than you approved</h3>
        <ul>
          <li v-for="line in diff.summary" :key="line">{{ line }}</li>
        </ul>
      </section>

      <section v-if="plugin.listing_only" class="note">
        <Icon name="alert" :size="18" />
        <p>These permissions are what the catalog says. Runewatt downloads the package and checks its real manifest before anything is installed.</p>
      </section>

      <template v-if="isTheme">
        <section class="appearance" aria-labelledby="ap-h">
          <span class="ap-icon"><Icon name="brush" :size="22" /></span>
          <div>
            <h3 id="ap-h">Changes appearance only — no permissions</h3>
            <p>A theme pack is data: colors, sizes and images. It can’t run code, see your devices, use the network or change anything in your home. Images are re-encoded by Runewatt before they’re shown.</p>
          </div>
        </section>
        <section v-if="pack" aria-labelledby="pk-h">
          <h3 id="pk-h">What’s inside</h3>
          <ul class="pk-themes">
            <li v-for="t in pack.themes" :key="t.id" :style="{ background: t.palette?.bg, color: t.palette?.ink }">
              <span class="pk-dot" :style="{ background: t.palette?.accent }"></span>
              <span class="pk-name">{{ t.name }}</span>
              <span class="pk-scheme">{{ t.scheme === 'dark' ? 'Dark' : 'Light' }} theme</span>
            </li>
          </ul>
          <p v-if="pack.templates.length" class="pk-tpl">
            {{ pack.templates.length }} dashboard {{ pack.templates.length === 1 ? 'template' : 'templates' }}: {{ pack.templates.map((t) => t.title).join(', ') }}.
            Templates do nothing until you create a dashboard from one.
          </p>
          <div v-if="pack.actions.length" class="pk-actions">
            <span>Its template buttons call</span>
            <code v-for="a in pack.actions" :key="a.service" :class="{ danger: a.sensitive }">{{ a.service }}<template v-if="a.sensitive"> (asks you first)</template></code>
          </div>
          <p v-if="sensitiveActions.length" class="scope-note">Buttons for sensitive actions always ask for confirmation, shown in your own app theme.</p>
        </section>
      </template>

      <section v-else aria-labelledby="perm-h">
        <h3 id="perm-h">It's asking to</h3>
        <ul class="perms">
          <li v-for="c in caps" :key="c.key" class="perm" :data-risk="c.risk">
            <label class="perm-row">
              <input
                type="checkbox"
                class="check"
                :checked="granted.has(c.key)"
                :disabled="mode === 'install' && !c.optional"
                @change="toggle(c.key, c.optional || mode === 'edit')"
              />
              <span class="perm-body">
                <span class="perm-title">
                  {{ c.info.title }}
                  <span class="pill" :class="{ 'pill-danger': c.risk === 'high', 'pill-warn': c.risk === 'medium' }">{{ riskLabel[c.risk] }}</span>
                  <span v-if="c.optional" class="pill">Optional</span>
                  <span v-else-if="mode === 'install'" class="pill">Required</span>
                </span>
                <span class="perm-desc">{{ c.info.describe(c.scope) }}</span>
                <span class="why"><span class="why-k">Why:</span> {{ c.justification }}</span>
              </span>
            </label>
          </li>
        </ul>
      </section>

      <section v-if="consent && !isTheme" aria-labelledby="scope-h">
        <h3 id="scope-h">What it adds to your home</h3>
        <dl class="scope">
          <template v-if="consent.entity_domains.length">
            <dt>Creates</dt>
            <dd>
              <span v-for="d in consent.entity_domains" :key="d.domain" class="pill" :class="{ 'pill-danger': d.sensitive }">
                {{ d.domain }}<template v-if="d.sensitive"> (sensitive)</template>
              </span>
              <span v-if="sensitive.length" class="scope-note">
                Sensitive devices only get codes or commands meant for them by name, and are never placed in your rooms automatically.
              </span>
            </dd>
          </template>
          <template v-else>
            <dt>Creates</dt>
            <dd>No devices or entities</dd>
          </template>
          <dt>Namespace</dt>
          <dd><code v-for="d in consent.domains" :key="d">{{ d }}</code></dd>
          <template v-if="consent.network_allow.length">
            <dt>Internet</dt>
            <dd>
              <code v-for="h in consent.network_allow" :key="h">{{ h }}</code>
              <span v-if="consent.allow_insecure_http" class="pill pill-danger">also unencrypted http</span>
            </dd>
          </template>
          <dt>Limits</dt>
          <dd>{{ consent.memory_mb }} MB memory, {{ Math.round(consent.storage_kb / 1024 * 10) / 10 }} MB storage</dd>
          <template v-if="consent.config_fields?.length">
            <dt>Settings</dt>
            <dd>
              <span v-for="f in consent.config_fields" :key="f.name" class="pill">{{ f.title || f.name }}<template v-if="f.required"> (required)</template></span>
            </dd>
          </template>
          <template v-if="(plugin.languages?.length ?? 0) > 1">
            <dt>Languages</dt>
            <dd>{{ languageNames(plugin.languages ?? []) }}</dd>
          </template>
        </dl>
      </section>

      <section v-if="mode === 'edit' && plugin.config_schema?.properties" aria-labelledby="cfg-h">
        <h3 id="cfg-h">Settings<NewPip id="plugin-settings" /></h3>
        <ConfigForm :schema="plugin.config_schema" :value="'config' in plugin ? plugin.config ?? {} : {}"
          :secrets="'config_secrets' in plugin ? plugin.config_secrets : undefined"
          @save="(c) => emit('config', c)" />
      </section>

      <div v-if="!isTheme" class="sandbox">
        <Icon name="shield" :size="20" />
        <p>Runs in an isolated WebAssembly sandbox with its own memory limit. It can't see your files, network or other plugins beyond what's allowed above, and you can change this later.</p>
      </div>

      <label v-if="needsAck" class="ack">
        <input v-model="acknowledged" type="checkbox" class="check" />
        <span>{{ ackText }}</span>
      </label>

      <footer class="foot">
        <button class="btn btn-ghost" type="button" @click="emit('close')">Cancel</button>
        <button class="btn btn-primary" type="button" :disabled="needsAck && !acknowledged" @click="emit('confirm', [...granted])">
          {{ isTheme ? 'Install theme pack' : mode === 'install' ? `Install with ${count} ${count === 1 ? 'permission' : 'permissions'}` : 'Save permissions' }}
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
