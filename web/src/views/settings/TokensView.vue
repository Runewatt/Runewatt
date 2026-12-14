<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import ScopeChip from '@/components/settings/ScopeChip.vue'
import TokenActivity from '@/components/settings/TokenActivity.vue'
import TokenBuilder from '@/components/settings/TokenBuilder.vue'
import { useHass } from '@/stores/hass'
import { useTokens } from '@/stores/tokens'
import { useBusy, vBusy } from '@/composables/busy'
import { PRESET_IDS, TOKEN_PREFIX, descendants, madeBy, tokenRisk, type Preset, type TokenRecord } from '@/tokens/model'
import { relative } from '@/utils/time'
import { slotted, t as tr, type Key } from '@/i18n'

const tokens = useTokens()
const hass = useHass()
const route = useRoute()
const router = useRouter()

const builderOpen = ref(false)
const builderPreset = ref<Preset['id'] | null>(null)
const confirming = ref<string | null>(null)
/** Token whose recent activity is shown. */
const showing = ref<string | null>(null)

onMounted(() => tokens.refresh())
watch(() => hass.ready, (r) => r && tokens.refresh())

// Deep links: /settings/tokens?new=1 and ?preset=mcp open the builder.
watch(
  () => route.query,
  (q) => {
    if (q.new || q.preset) {
      builderPreset.value = PRESET_IDS.find((p) => p === q.preset) ?? null
      builderOpen.value = true
    }
  },
  { immediate: true },
)
function closeBuilder() {
  builderOpen.value = false
  if (route.query.new || route.query.preset) router.replace({ query: {} })
}
function openBuilder(p: Preset['id'] | null = null) {
  builderPreset.value = p
  builderOpen.value = true
}

const sorted = computed(() => [...tokens.list].sort((a, b) => b.created_at.localeCompare(a.created_at)))

const expired = (t: TokenRecord) => !!t.expires_at && Date.parse(t.expires_at) < Date.now()
const soon = (t: TokenRecord) => !!t.expires_at && !expired(t) && Date.parse(t.expires_at) - Date.now() < 7 * 86_400_000

const KIND: Record<TokenRecord['kind'], { label: Key; icon: 'robot' | 'key' | 'sparkle' | 'link' | 'monitor' }> = {
  user: { label: 'tv.k_user', icon: 'key' },
  session: { label: 'tv.k_session', icon: 'monitor' },
  share: { label: 'tv.k_share', icon: 'link' },
  mcp: { label: 'tv.k_mcp', icon: 'robot' },
  card: { label: 'tv.k_card', icon: 'sparkle' },
}

/** Who made each token (undefined: you; null: a token that's gone) and what it made. */
const lineages = computed(() => {
  const out = new Map<string, { parent: TokenRecord | null | undefined; children: TokenRecord[] }>()
  for (const t of tokens.list) {
    const m = madeBy(tokens.list, t)
    out.set(t.id, { parent: m.kind === 'you' ? undefined : m.kind === 'token' ? m.token : null, children: descendants(tokens.list, t.id) })
  }
  return out
})
const lineage = (t: TokenRecord) => lineages.value.get(t.id) ?? { parent: undefined, children: [] }

/** What revoking `t` also revokes, as a sentence (empty when nothing). */
function alsoRevokes(t: TokenRecord): string {
  const kids = lineage(t).children
  if (!kids.length) return ''
  const names = kids.slice(0, 3).map((k) => k.name)
  if (kids.length === 1) return tr('tv.also_one', { name: names[0]! })
  if (kids.length > 3) return tr('tv.also_more', { total: kids.length, names: names.join(', '), count: kids.length - 3 })
  return tr('tv.also_many', { count: kids.length, names: names.join(', ') })
}

const busy = useBusy()
async function revoke(id: string) {
  if (await busy.run(`revoke:${id}`, () => tokens.revoke(id))) confirming.value = null
}
</script>

<template>
  <div class="tokens">
    <header class="intro">
      <div class="intro-copy">
        <h2>{{ tr('tv.title') }}</h2>
        <p class="hint">
          <template v-for="(part, i) in slotted(tr('tv.intro'))" :key="i"
            ><code v-if="part.slot">{{ TOKEN_PREFIX }}</code><template v-else>{{ part.text }}</template></template
          >
        </p>
      </div>
      <button class="btn btn-primary" type="button" :disabled="tokens.supported === false" @click="openBuilder()"><Icon name="plus" :size="18" />{{ tr('tk.create') }}</button>
    </header>

    <div v-if="tokens.supported === false" class="unsupported">
      <Icon name="alert" :size="20" />
      <p>{{ tr('tv.unsupported') }}</p>
    </div>

    <div v-else-if="tokens.supported && !sorted.length" class="empty">
      <Icon name="key" :size="28" />
      <h3>{{ tr('tv.none') }}</h3>
      <p class="hint">{{ tr('tv.none_hint') }}</p>
      <div class="row">
        <button class="btn" type="button" @click="openBuilder('readonly')">{{ tr('tk.p_readonly') }}</button>
        <button class="btn" type="button" @click="openBuilder('mcp')"><Icon name="robot" :size="18" />{{ tr('tv.mcp_agent') }}</button>
      </div>
    </div>

    <ul v-else class="list" :aria-label="tr('tv.list')">
      <li v-for="t in sorted" :key="t.id" class="tok" :class="{ expired: expired(t), confirming: confirming === t.id }" :data-risk="tokenRisk(t.scopes, tokens.scopes)">
        <div class="tok-main">
          <span class="kind" :title="tr(KIND[t.kind].label)"><Icon :name="KIND[t.kind].icon" :size="20" /></span>
          <div class="ident">
            <h3>{{ t.name }}</h3>
            <p class="sub">
              <span>{{ tr(KIND[t.kind].label) }}</span>
              <code class="hint-code" :aria-label="tr('tv.ends', { hint: t.hint })">{{ TOKEN_PREFIX }}…{{ t.hint }}</code>
            </p>
            <p v-if="lineage(t).parent !== undefined" class="lineage" data-testid="token-parent">
              <Icon name="link" :size="14" />
              <span v-if="lineage(t).parent">
                <template v-for="(part, i) in slotted(tr('tv.made_by'))" :key="i"
                  ><strong v-if="part.slot">{{ lineage(t).parent!.name }}</strong><template v-else>{{ part.text }}</template></template
                >
              </span>
              <span v-else>{{ tr('tv.made_gone') }}</span>
            </p>
            <p v-if="lineage(t).children.length" class="lineage" data-testid="token-children">
              <Icon name="key" :size="14" />
              <span>{{ tr('tv.made', { count: lineage(t).children.length, names: lineage(t).children.map((k) => k.name).join(', ') }) }}</span>
            </p>
          </div>
          <div class="chips">
            <ScopeChip v-for="s in t.scopes" :key="s" :scope="s" :catalog="tokens.scopes" />
          </div>
        </div>
        <dl class="facts">
          <div>
            <dt>{{ tr('tv.last_used') }}</dt>
            <dd>{{ relative(t.last_used_at, tr('tk.never')) }}</dd>
          </div>
          <div>
            <dt>{{ tr('tv.created') }}</dt>
            <dd>{{ relative(t.created_at, '–') }}</dd>
          </div>
          <div>
            <dt>{{ tr('tk.expires') }}</dt>
            <dd :class="{ warn: soon(t), bad: expired(t) }">{{ expired(t) ? tr('tv.expired') : relative(t.expires_at, tr('tk.never')) }}</dd>
          </div>
        </dl>
        <div class="actions">
          <template v-if="confirming === t.id">
            <span class="confirm-text">{{ tr('tv.stops') }} {{ alsoRevokes(t) }}</span>
            <button class="btn btn-small btn-ghost" type="button" @click="confirming = null">{{ tr('tv.keep') }}</button>
            <button v-busy="busy.is(`revoke:${t.id}`)" class="btn btn-small btn-danger" type="button" data-autofocus @click="revoke(t.id)">{{ tr('tv.revoke_x', { name: t.name }) }}</button>
          </template>
          <template v-else>
            <button
              class="btn btn-small btn-ghost"
              type="button"
              :aria-expanded="showing === t.id"
              :aria-label="tr('tk.activity_of', { name: t.name })"
              @click="showing = showing === t.id ? null : t.id"
            >
              <Icon name="clock" :size="16" />{{ tr('tv.activity') }}
            </button>
            <button class="btn btn-small btn-ghost" type="button" :aria-label="tr('tv.revoke_x', { name: t.name })" @click="confirming = t.id"><Icon name="trash" :size="16" />{{ tr('tv.revoke') }}</button>
          </template>
        </div>
        <TokenActivity v-if="showing === t.id" class="tok-activity" :token-id="t.id" :token-name="t.name" />
      </li>
    </ul>

    <TokenBuilder :open="builderOpen" :preset="builderPreset" @close="closeBuilder" />
  </div>
</template>

<style scoped>
.tokens {
  display: grid;
  gap: 24px;
  min-width: 0;
  container-type: inline-size;
}
.intro {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: flex-start;
  gap: 16px;
}
.intro-copy {
  display: grid;
  gap: 6px;
  flex: 1 1 24rem;
  min-width: 0;
}
h2 {
  font-size: var(--t-xl);
}
/* The page title, the same size as other settings pages' titles. */
.intro-copy h2 {
  font-size: var(--t-2xl, 1.6rem);
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
  max-width: 66ch;
}
code {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: 0.92em;
}
.unsupported,
.empty {
  display: grid;
  justify-items: start;
  gap: 10px;
  padding: 22px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
}
.unsupported {
  display: flex;
  align-items: flex-start;
}
.row {
  display: flex;
  gap: 8px;
  flex-wrap: wrap;
}

.list {
  list-style: none;
  margin: 0;
  padding: 0;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  box-shadow: var(--elev-1);
  outline: var(--outline-w) solid var(--line);
  overflow: hidden;
}
.tok {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  grid-template-areas:
    'main facts'
    'main actions'
    'activity activity';
  gap: 10px 28px;
  padding: 18px 20px;
  border-left: 4px solid var(--state-locked);
}
.tok + .tok {
  border-top: 1px solid var(--line);
}
.tok[data-risk='review'] {
  border-left-color: var(--warn);
}
.tok[data-risk='high'] {
  border-left-color: var(--danger);
}
.tok.expired {
  opacity: 0.6;
}
.tok-main {
  grid-area: main;
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: 4px 14px;
  align-items: start;
  min-width: 0;
}
.ident { min-width: 0; overflow-wrap: anywhere; }
.kind {
  grid-row: span 2;
  width: 42px;
  height: 42px;
  border-radius: 14px;
  display: grid;
  place-items: center;
  background: var(--surface-2);
  color: var(--ink);
}
.ident h3 {
  font-size: var(--t-l);
}
.sub {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 14px;
  font-size: var(--t-s);
  color: var(--ink-muted);
  margin-top: 2px;
}
.lineage {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  font-size: var(--t-s);
  color: var(--ink-muted);
  margin-top: 4px;
}
/* Pin the icon to the first line when the text wraps. */
.lineage > :first-child {
  flex: none;
  margin-top: 3px;
}
.lineage strong {
  color: var(--ink);
  font-weight: var(--weight-label);
}
.hint-code {
  color: var(--ink-muted);
}
.chips {
  grid-column: 2;
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 8px;
}
.facts {
  grid-area: facts;
  display: grid;
  /* The same columns on every row, so Last used, Created and Expires line up down the list. */
  grid-template-columns: repeat(3, 8.5rem);
  gap: 4px 22px;
  margin: 0;
  font-size: var(--t-s);
}
.facts dt {
  color: var(--ink-muted);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
}
.facts dd {
  margin: 0;
  font-weight: var(--weight-strong);
  overflow-wrap: anywhere;
}
.facts .warn {
  color: var(--warn);
}
.facts .bad {
  color: var(--danger);
}
.actions {
  grid-area: actions;
  display: flex;
  justify-content: flex-end;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
/* The confirmation is a sentence or two: give it the row's full width, so it doesn't squeeze
   the token's own details. */
.tok.confirming {
  grid-template-areas:
    'main facts'
    'actions actions'
    'activity activity';
}
.tok-activity {
  grid-area: activity;
}
.confirm-text {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
@container (max-width: 60rem) {
  .tok,
  .tok.confirming {
    grid-template-columns: 1fr;
    grid-template-areas: 'main' 'facts' 'actions' 'activity';
  }
  .facts {
    grid-template-columns: repeat(3, minmax(0, 1fr));
    max-width: 34rem;
  }
  .actions {
    justify-content: flex-start;
  }
}
</style>
