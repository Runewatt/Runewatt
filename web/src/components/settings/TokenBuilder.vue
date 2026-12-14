<script setup lang="ts">
import SecretValue from '@/components/settings/SecretValue.vue'
import { computed, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import Sheet from '@/components/Sheet.vue'
import NewPip from '@/components/NewPip.vue'
import CopyButton from './CopyButton.vue'
import ScopeChip from './ScopeChip.vue'
import { useHass } from '@/stores/hass'
import { useTokens } from '@/stores/tokens'
import { locale, t } from '@/i18n'
import { vRoving } from '@/composables/roving'
import { vBusy } from '@/composables/busy'
import { idPart } from '@/composables/describedBy'
import {
  PRESETS,
  describeScope,
  isValidArg,
  makeScope,
  parseScope,
  scopeDescription,
  scopeRisk,
  scopeTitle,
  tokenRisk,
  type CreateTokenResult,
  type Preset,
  type Risk,
  type ScopeInfo,
} from '@/tokens/model'

const props = defineProps<{ open: boolean; preset?: Preset['id'] | null }>()
const emit = defineEmits<{ close: [] }>()

const tokens = useTokens()
const hass = useHass()

type PresetChoice = Preset['id'] | 'custom'
const name = ref('')
const choice = ref<PresetChoice>('readonly')
const scopes = ref<string[]>([])
const expiry = ref<string>('90')
const ack = ref(false)
const busy = ref(false)
const result = ref<CreateTokenResult | null>(null)
const nameInput = ref<HTMLInputElement | null>(null)

const EXPIRY = computed(() => [
  ...[7, 30, 90].map((d) => ({ v: String(d), label: t('tk.days', { count: d }) })),
  { v: '365', label: t('tk.year') },
  { v: 'never', label: t('tk.never') },
])

function applyPreset(id: PresetChoice) {
  choice.value = id
  if (id === 'custom') return
  const p = PRESETS.find((x) => x.id === id)!
  scopes.value = [...p.scopes]
  if (!name.value || name.value === t('tk.ai_name') || PRESETS.some((x) => x.name === name.value)) name.value = p.kind === 'mcp' ? t('tk.ai_name') : ''
  expiry.value = p.kind === 'mcp' || id === 'admin' ? '30' : '90'
}

// Reset every time the sheet opens.
watch(
  () => props.open,
  (o) => {
    if (!o) return
    result.value = null
    ack.value = false
    busy.value = false
    name.value = ''
    applyPreset(props.preset ?? 'readonly')
  },
  { immediate: true },
)

// Any manual edit that no longer matches a preset makes the choice "custom".
watch(
  scopes,
  (s) => {
    if (choice.value === 'custom') return
    const p = PRESETS.find((x) => x.id === choice.value)
    if (!p || p.scopes.length !== s.length || p.scopes.some((x) => !s.includes(x))) choice.value = 'custom'
  },
  { deep: true },
)

const catalog = computed(() => tokens.scopes)
const overall = computed<Risk>(() => (scopes.value.length ? tokenRisk(scopes.value, catalog.value) : 'low'))
const summary = computed(() =>
  [...scopes.value]
    .map((s) => ({ s, risk: scopeRisk(s, catalog.value), text: describeScope(s, catalog.value) }))
    .sort((a, b) => ['high', 'review', 'low'].indexOf(a.risk) - ['high', 'review', 'low'].indexOf(b.risk)),
)
// English runs the lines into a sentence; other languages keep each line's own capitals (German nouns).
const highLines = computed(() => summary.value.filter((x) => x.risk === 'high').map((x) => (locale.value.startsWith('en') ? x.text.toLowerCase() : x.text)))
const canCreate = computed(() => name.value.trim().length > 0 && scopes.value.length > 0 && (overall.value !== 'high' || ack.value))
watch(overall, () => (ack.value = false))
// Say why Create is disabled: with a long custom list the reason can be off screen.
const blocker = computed(() => {
  if (!name.value.trim()) return t('tk.need_name')
  if (!scopes.value.length) return t('tk.need_scope')
  if (overall.value === 'high' && !ack.value) return t('tk.need_ack')
  return ''
})

// ---- custom builder ----
const args = ref<Record<string, string>>({})
const literalScopes = computed(() => catalog.value.filter((c) => !c.pattern))
const patternScopes = computed(() => catalog.value.filter((c) => c.pattern))
const isOn = (c: ScopeInfo) => scopes.value.includes(c.scope)
function toggleLiteral(c: ScopeInfo) {
  scopes.value = isOn(c) ? scopes.value.filter((s) => s !== c.scope) : [...scopes.value, c.scope]
}
const valuesFor = (c: ScopeInfo) => scopes.value.filter((s) => parseScope(s, catalog.value).info?.scope === c.scope)
function addArg(c: ScopeInfo) {
  const a = (args.value[c.scope] ?? '').trim()
  if (!isValidArg(c, a)) return
  const s = makeScope(c, a)
  if (!scopes.value.includes(s)) scopes.value = [...scopes.value, s]
  args.value[c.scope] = ''
}
const removeScope = (s: string) => (scopes.value = scopes.value.filter((x) => x !== s))
const argInvalid = (c: ScopeInfo) => {
  const a = (args.value[c.scope] ?? '').trim()
  return a !== '' && !isValidArg(c, a)
}

// Suggestions come from the house itself: its domains and a few entity globs.
const domains = computed(() => [...new Set(Object.keys(hass.entities).map((id) => id.split('.')[0]!))].sort())
const suggestions = (c: ScopeInfo) => {
  if (c.scope.startsWith('services:call:')) return ['*', ...domains.value]
  if (c.scope.startsWith('states:read:')) return ['*', ...domains.value.map((d) => `${d}.*`)]
  return ['*', 'state_changed', 'call_service']
}
const placeholder = (c: ScopeInfo) =>
  c.scope.startsWith('services:call:')
    ? `light ${t('tk.or')} light.turn_on`
    : c.scope.startsWith('states:read:')
      ? `light.* ${t('tk.or')} sensor.kitchen_*`
      : 'state_changed'

async function create() {
  if (!canCreate.value || busy.value) return
  busy.value = true
  const kind = choice.value === 'mcp' || scopes.value.includes('mcp') ? 'mcp' : 'user'
  try {
    const res = await tokens.create({
      name: name.value.trim(),
      scopes: scopes.value,
      expires_in_days: expiry.value === 'never' ? 'never' : Number(expiry.value),
      kind,
    })
    if (res) result.value = res
  } finally {
    busy.value = false
  }
}

const RISK_TEXT = computed<Record<Risk, string>>(() => ({
  low: t('tk.v_low'),
  review: t('tk.v_review'),
  high: t('tk.v_high'),
}))
</script>

<template>
  <Sheet :open="open" labelledby="tb-title" width="620px" @close="emit('close')">
    <div class="tb">
      <div class="top">
        <div>
          <h2 id="tb-title">{{ result ? t('tk.new_title') : t('tk.create_title') }}</h2>
          <p class="sub">{{ result ? result.record.name : t('tk.create_sub') }}</p>
        </div>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>

      <!-- One-time reveal -->
      <template v-if="result">
        <div class="keycard" role="group" aria-labelledby="key-label">
          <span id="key-label" class="key-label"><Icon name="key" :size="18" />{{ t('tk.access_token') }}</span>
          <SecretValue class="secret" data-testid="token-secret" :value="result.token" :label="t('tk.access_token')" />
          <CopyButton :text="result.token" :label="t('tk.copy')" primary data-autofocus />
        </div>
        <p class="once"><Icon name="eye" :size="18" />{{ t('tk.once') }}</p>
        <section class="use" aria-labelledby="use-h">
          <h3 id="use-h">{{ t('tk.how_use') }}</h3>
          <p class="hint">{{ t('tk.bearer') }}</p>
          <pre><code>Authorization: Bearer runewatt_…</code></pre>
          <div class="chips">
            <ScopeChip v-for="s in result.record.scopes" :key="s" :scope="s" :catalog="catalog" />
          </div>
        </section>
        <footer class="foot">
          <button class="btn btn-primary" type="button" @click="emit('close')">{{ t('gen.done') }}</button>
        </footer>
      </template>

      <!-- Compose -->
      <template v-else>
        <label class="field">
          <span>{{ t('nd.name') }}</span>
          <input ref="nameInput" v-model="name" class="input" maxlength="64" :placeholder="t('tk.ph_name')" data-autofocus />
        </label>

        <section aria-labelledby="preset-h">
          <h3 id="preset-h">{{ t('tk.for_what') }}<NewPip id="agent-presets" /></h3>
          <div class="presets" role="radiogroup" v-roving aria-labelledby="preset-h">
            <button v-for="p in PRESETS" :key="p.id" type="button" role="radio" class="preset" :aria-checked="choice === p.id" @click="applyPreset(p.id)">
              <span class="pname">{{ p.name }}</span>
              <span class="pblurb">{{ p.blurb }}</span>
              <span class="prisk" :data-risk="tokenRisk(p.scopes, catalog)"></span>
            </button>
            <button type="button" role="radio" class="preset" :aria-checked="choice === 'custom'" @click="applyPreset('custom')">
              <span class="pname">{{ t('tk.custom') }}</span>
              <span class="pblurb">{{ t('tk.custom_b') }}</span>
            </button>
          </div>
        </section>

        <section v-if="choice === 'custom'" class="custom" aria-labelledby="custom-h">
          <h3 id="custom-h">{{ t('tk.perms') }}</h3>
          <ul class="perm-list">
            <li v-for="c in patternScopes" :key="c.scope" class="perm">
              <div class="perm-head">
                <span class="perm-title">{{ scopeTitle(c) }}</span>
                <span class="perm-desc">{{ scopeDescription(c) }}</span>
              </div>
              <div class="perm-arg">
                <input
                  v-model="args[c.scope]"
                  class="input input-small"
                  :list="`sugg-${c.scope}`"
                  :placeholder="placeholder(c)"
                  :aria-label="t('tk.add_pattern', { title: scopeTitle(c) })"
                  :aria-invalid="argInvalid(c)"
                  :aria-describedby="argInvalid(c) ? `arg-err-${idPart(c.scope)}` : undefined"
                  @keydown.enter.prevent="addArg(c)"
                />
                <datalist :id="`sugg-${c.scope}`">
                  <option v-for="sg in suggestions(c)" :key="sg" :value="sg" />
                </datalist>
                <button class="btn btn-small" type="button" :disabled="!args[c.scope] || argInvalid(c)" @click="addArg(c)"><Icon name="plus" :size="16" />{{ t('ed.add') }}</button>
              </div>
              <small v-if="argInvalid(c)" :id="`arg-err-${idPart(c.scope)}`" class="arg-err">{{ t('tk.bad_pattern', { example: placeholder(c) }) }}</small>
              <div v-if="valuesFor(c).length" class="chips">
                <button v-for="s in valuesFor(c)" :key="s" type="button" class="chip-btn" :aria-label="t('tk.remove', { what: describeScope(s, catalog) })" @click="removeScope(s)">
                  <ScopeChip :scope="s" :catalog="catalog" /><Icon name="close" :size="14" />
                </button>
              </div>
            </li>
            <li v-for="c in literalScopes" :key="c.scope" class="perm literal">
              <label class="perm-row">
                <input type="checkbox" class="check" :checked="isOn(c)" @change="toggleLiteral(c)" />
                <span class="perm-head">
                  <span class="perm-title">{{ scopeTitle(c) }}</span>
                  <span class="perm-desc">{{ scopeDescription(c) }}</span>
                </span>
                <span class="risk-tag" :data-risk="c.risk">{{ c.risk === 'high' ? t('tk.tag_high') : c.risk === 'review' ? t('tk.tag_review') : t('tk.tag_low') }}</span>
              </label>
            </li>
          </ul>
        </section>

        <label class="field expiry">
          <span>{{ t('tk.expires') }}</span>
          <select v-model="expiry" class="input">
            <option v-for="e in EXPIRY" :key="e.v" :value="e.v">{{ e.label }}</option>
          </select>
        </label>

        <section class="summary" :data-risk="overall" aria-labelledby="sum-h" aria-live="polite">
          <h3 id="sum-h">{{ t('tk.can') }}</h3>
          <p v-if="!scopes.length" class="hint">{{ t('tk.nothing_yet') }}</p>
          <ul v-else class="sum-lines">
            <li v-for="l in summary" :key="l.s" :data-risk="l.risk">{{ l.text }}<code>{{ l.s }}</code></li>
          </ul>
          <p class="verdict">{{ RISK_TEXT[overall] }}</p>
          <label v-if="overall === 'high'" class="ack">
            <input v-model="ack" type="checkbox" class="check" />
            <span>{{ t('tk.ack', { list: highLines.join(', ') }) }}</span>
          </label>
        </section>

        <footer class="foot">
          <p v-if="blocker" class="blocker" aria-live="polite">{{ blocker }}</p>
          <button class="btn btn-ghost" type="button" @click="emit('close')">{{ t('gen.cancel') }}</button>
          <button v-busy="busy" class="btn btn-primary" type="button" :disabled="!canCreate" @click="create">
            <Icon name="key" :size="18" />{{ t('tk.create') }}
          </button>
        </footer>
      </template>
    </div>
  </Sheet>
</template>

<style scoped>
.tb {
  padding: 22px 22px 18px;
  display: grid;
  gap: 22px;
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
.sub,
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin-top: 4px;
}
h3 {
  font-size: var(--t-m);
  margin-bottom: 10px;
}
.presets {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
}
.preset {
  position: relative;
  display: grid;
  gap: 3px;
  align-content: start;
  padding: 12px 14px;
  text-align: left;
  border-radius: var(--radius-m);
  background: var(--surface);
  border: 2px solid transparent;
  outline: var(--outline-w) solid var(--line);
  transition: border-color 160ms;
}
.preset[aria-checked='true'] {
  border-color: var(--selection);
  background: color-mix(in oklab, var(--selection) 7%, var(--surface));
}
.pname {
  font-weight: var(--weight-strong);
  padding-right: 18px;
}
.pblurb {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.prisk {
  position: absolute;
  top: 15px;
  right: 14px;
  width: 9px;
  height: 9px;
  border-radius: var(--radius-dot);
  background: var(--state-locked);
}
.prisk[data-risk='review'] {
  background: var(--warn);
}
.prisk[data-risk='high'] {
  background: var(--danger);
}

.perm-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 2px;
  border-radius: var(--radius-m);
  overflow: hidden;
}
.perm {
  background: var(--surface);
  padding: 12px 14px;
  display: grid;
  gap: 8px;
}
.perm-head {
  display: grid;
  gap: 2px;
}
.perm-title {
  font-weight: var(--weight-strong);
}
.perm-desc {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.perm-arg {
  display: flex;
  gap: 8px;
}
.input-small {
  min-height: 36px;
  font-size: var(--t-s);
}
.input[aria-invalid='true'] {
  border-color: var(--danger);
}
.arg-err {
  display: block;
  margin-top: 4px;
  color: var(--danger);
  font-size: var(--t-xs);
}
.perm-row {
  display: grid;
  grid-template-columns: auto 1fr auto;
  align-items: center;
  gap: 12px;
  cursor: pointer;
}
.check {
  width: 20px;
  height: 20px;
  accent-color: var(--accent);
}
.risk-tag {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
}
.risk-tag[data-risk='high'] {
  color: var(--danger);
}
.risk-tag[data-risk='review'] {
  color: var(--warn);
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
.chip-btn {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  border-radius: var(--radius-pill);
  color: var(--ink-muted);
}
.chip-btn:hover {
  color: var(--danger);
}
.expiry {
  max-width: 240px;
}

.summary {
  border-radius: var(--radius-m);
  padding: 16px 16px 14px;
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border-left: 4px solid var(--state-locked);
  display: grid;
  gap: 10px;
}
.summary[data-risk='review'] {
  border-left-color: var(--warn);
}
.summary[data-risk='high'] {
  border-left-color: var(--danger);
  background: color-mix(in oklab, var(--danger) 7%, var(--surface));
}
.summary h3 {
  margin: 0;
}
.sum-lines {
  margin: 0;
  padding: 0;
  list-style: none;
  display: grid;
  gap: 4px;
}
.sum-lines li {
  display: flex;
  align-items: baseline;
  gap: 10px;
  flex-wrap: wrap;
}
.sum-lines li::before {
  content: '';
  width: 8px;
  height: 8px;
  border-radius: var(--radius-dot);
  background: var(--state-locked);
  flex: none;
  transform: translateY(-1px);
}
.sum-lines li[data-risk='review']::before {
  background: var(--warn);
}
.sum-lines li[data-risk='high']::before {
  background: var(--danger);
}
.sum-lines code {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.verdict {
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
}
.ack {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  cursor: pointer;
}
.foot {
  display: flex;
  justify-content: flex-end;
  align-items: center;
  gap: 8px;
  position: sticky;
  bottom: 0;
  padding-top: 10px;
  background: linear-gradient(to bottom, transparent, var(--bg) 30%);
}

.blocker {
  margin-right: auto;
  font-size: var(--t-s);
  color: var(--ink-muted);
}

/* The one-time reveal: the token sits on its own key card. */
.keycard {
  position: relative;
  overflow: hidden;
  display: grid;
  gap: 14px;
  padding: 20px;
  border-radius: var(--radius-l);
  color: var(--accent-ink);
  background:
    radial-gradient(120% 140% at 0% 0%, color-mix(in oklab, var(--accent) 80%, var(--ink)) 0%, transparent 60%),
    var(--accent);
  box-shadow: var(--elev-2);
}
.keycard::after {
  content: '';
  position: absolute;
  inset: 0;
  background: linear-gradient(110deg, transparent 30%, rgba(255, 255, 255, 0.35) 48%, transparent 66%);
  transform: translateX(-100%);
  animation: shine 1.4s 200ms var(--ease-out) 1 forwards;
  pointer-events: none;
}
@keyframes shine {
  to {
    transform: translateX(100%);
  }
}
.key-label {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.secret {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: 1.05rem;
  word-break: break-all;
  line-height: 1.45;
  padding: 12px 14px;
  border-radius: var(--radius-s);
  background: color-mix(in oklab, var(--accent-ink) 14%, transparent);
  user-select: all;
}
.keycard .copy {
  justify-self: start;
  background: var(--accent-ink);
  color: var(--accent);
}
.once {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  padding: 12px 14px;
  border-radius: var(--radius-m);
  background: var(--warn-soft);
}
.use {
  display: grid;
  gap: 8px;
}
.use pre {
  margin: 0;
  padding: 10px 12px;
  border-radius: var(--radius-s);
  background: var(--surface);
  font-size: var(--t-s);
  overflow-x: auto;
}
@media (max-width: 560px) {
  .presets {
    grid-template-columns: 1fr;
  }
}
</style>
