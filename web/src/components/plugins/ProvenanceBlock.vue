<script setup lang="ts">
import { computed } from 'vue'
import Icon from '../Icon.vue'
import NewPip from '../NewPip.vue'
import { locale, slotted, t, type Key } from '@/i18n'
import { trustTier, type PluginSource, type Provenance, type TrustTier } from '@/plugins/types'

// Trust is shown by *tier* (runewatt-pkg TrustTier). The publisher shown is the key that signed
// the package; what the manifest says about its author and repository is labeled "claimed",
// because whoever packs the plugin writes those fields (v0.1 review L4).
// Below it, in the full block, what the repository says of itself (a fork, archived) and what
// the catalog noticed (a name like another plugin's, an id another plugin uses).
const props = defineProps<{
  provenance: Provenance
  compact?: boolean
  source?: PluginSource | null
  similarTo?: { id: string; name: string }[] | null
  sameIdAs?: { id: string; name: string } | null
}>()
const similarNames = computed(() => (props.similarTo ?? []).map((p) => p.name || p.id).join(', '))
const facts = computed(() => !!(props.source?.fork_of || props.source?.archived || similarNames.value || props.sameIdAs))
const short = (d: string) => d.replace('sha256:', '').slice(0, 12)
const tier = computed(() => trustTier(props.provenance))
const logIndex = computed(() => props.provenance.transparency_log_index ?? props.provenance.log_index)
const ok = computed(() => tier.value === 'verified' || tier.value === 'repo' || tier.value === 'signed')
const BADGE: Record<TrustTier, Key> = { verified: 'pb.b_verified', repo: 'pb.b_repo', signed: 'pb.b_signed', community: 'pb.b_community', sideloaded: 'pb.b_sideloaded' }
const badge = computed(() => t(BADGE[tier.value]))
// On cards the badge is an exception marker: a package signed by a key you trust is the normal
// case and says nothing, so only Verified (built from a pinned repo), From GitHub, Community and
// Sideloaded show. The full block in the capability sheet always explains the tier.
const quiet = computed(() => props.compact && tier.value === 'signed')
const claimed = computed(() => {
  const p = props.provenance
  if (!p.claimed_author && !p.claimed_repo) return ''
  return [p.claimed_author, p.claimed_repo].filter(Boolean).join(', ')
})
const repository = computed(() => {
  const p = props.provenance
  return (tier.value === 'repo' ? p.github_repo ?? p.source_repo : p.source_repo) ?? ''
})
const repositoryName = computed(() => repository.value.replace(/^(?:https:\/\/)?github\.com\//i, '').replace(/\/$/, ''))
const commitUrl = computed(() => {
  const sha = props.provenance.commit
  const repo = repositoryName.value
  if (!sha || !/^[a-f0-9]{7,40}$/i.test(sha) || !/^[a-z0-9][a-z0-9-]*\/[a-z0-9_.-]+$/i.test(repo)) return undefined
  if (['.', '..'].includes(repo.split('/')[1]!)) return undefined
  return `https://github.com/${repo}/commit/${sha}`
})
/** Keep workflow and commit as slots so the commit remains a link in expanded details. */
const built = computed(() => {
  const p = props.provenance
  const commit = p.commit ? t('pb.at_commit', { sha: '{commit}' }) : ''
  const log = logIndex.value != null ? t('pb.in_log', { n: logIndex.value.toLocaleString(locale.value) }) : ''
  return slotted(t(tier.value === 'verified' ? 'pb.v_d' : 'pb.r_d', { commit, log }))
})
const workflow = computed(() => props.provenance.workflow ?? t(tier.value === 'verified' ? 'pb.its_workflow' : 'pb.a_workflow'))
</script>

<template>
  <div v-if="compact && !quiet" class="badge" :class="ok ? 'ok' : tier === 'community' ? 'warn' : 'bad'" :title="provenance.label ?? badge">
    <Icon :name="ok ? 'shieldCheck' : 'shieldAlert'" :size="15" />
    {{ badge }}
  </div>
  <div v-else-if="!compact" class="prov" :class="ok ? 'ok' : 'bad'">
    <Icon :name="ok ? 'shieldCheck' : 'shieldAlert'" :size="22" class="pi" />
    <div class="pb">
      <template v-if="tier === 'verified' || tier === 'repo'">
        <p class="pt">{{ badge }}<NewPip v-if="tier === 'verified'" id="verified-plugins" /></p>
        <p v-if="repositoryName || provenance.commit" class="pd source">
          <span v-if="repositoryName">{{ repositoryName }}</span>
          <span v-if="repositoryName && provenance.commit" aria-hidden="true"> · </span>
          <a v-if="commitUrl" :href="commitUrl" target="_blank" rel="noopener noreferrer"><code>{{ provenance.commit?.slice(0, 7) }}</code></a>
          <code v-else-if="provenance.commit">{{ provenance.commit.slice(0, 7) }}</code>
        </p>
        <details class="build-details">
          <summary>{{ t('pb.build_details') }}</summary>
          <p class="pd">
            <template v-for="(part, i) in built" :key="i">
              <code v-if="part.slot === 'workflow'">{{ workflow }}</code>
              <template v-else-if="part.slot === 'commit'">
                <a v-if="commitUrl" :href="commitUrl" target="_blank" rel="noopener noreferrer"><code>{{ provenance.commit?.slice(0, 7) }}</code></a>
                <code v-else>{{ provenance.commit?.slice(0, 7) }}</code>
              </template>
              <template v-else>{{ part.text }}</template>
            </template>
            {{ tier === 'verified' ? t('pb.v_digest', { digest: short(provenance.digest) }) : t('pb.r_more') }}
          </p>
        </details>
      </template>
      <template v-else-if="tier === 'signed'">
        <p class="pt">{{ t('pb.signed_t', { signer: provenance.signer ?? '' }) }}</p>
        <p class="pd">{{ t('pb.signed_d', { digest: short(provenance.digest) }) }}</p>
      </template>
      <template v-else-if="tier === 'community'">
        <p class="pt">{{ t('pb.comm_t') }}</p>
        <p class="pd">{{ t('pb.comm_d') }}</p>
      </template>
      <template v-else-if="provenance.github_repo">
        <p class="pt">{{ t('pb.gh_t', { repo: provenance.github_repo }) }}</p>
        <p class="pd">{{ t('pb.gh_d') }}</p>
      </template>
      <template v-else>
        <p class="pt">{{ t('pb.unk_t') }}</p>
        <p class="pd">{{ t('pb.unk_d') }}</p>
      </template>
      <p v-if="claimed && tier !== 'verified'" class="claimed"><span class="ck">{{ t('pb.claims') }}</span> {{ claimed }} <span class="cn">{{ t('pb.not_verified') }}</span></p>
      <ul v-if="facts" class="facts" data-testid="provenance-facts">
        <li v-if="source?.fork_of" class="fact"><Icon name="copy" :size="14" />{{ t('pb.fork_of', { repo: source.fork_of }) }}</li>
        <li v-if="source?.archived" class="fact warn"><Icon name="alert" :size="14" />{{ t('pb.archived') }}</li>
        <li v-if="similarNames" class="fact warn" data-testid="similar-to"><Icon name="alert" :size="14" />{{ t('pb.similar', { names: similarNames }) }}</li>
        <li v-if="sameIdAs" class="fact warn" data-testid="same-id"><Icon name="alert" :size="14" />{{ t('pb.same_id', { name: sameIdAs.name || sameIdAs.id }) }}</li>
      </ul>
    </div>
  </div>
</template>

<style scoped>
.badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  padding: 3px 9px 3px 7px;
  border-radius: var(--radius-pill);
}
/* Text leans toward the ink, as pills do (base.css), to stay readable on its own tint. */
.badge.ok {
  background: var(--on-soft);
  color: color-mix(in oklab, var(--on) 70%, var(--ink));
}
.badge.warn {
  background: var(--warn-soft, var(--danger-soft));
  color: color-mix(in oklab, var(--warn, var(--danger)) 70%, var(--ink));
}
.badge.bad {
  background: var(--danger-soft);
  color: color-mix(in oklab, var(--danger) 70%, var(--ink));
}
.prov {
  display: flex;
  gap: 12px;
  padding: 14px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
}
.prov.ok .pi {
  color: var(--on);
}
.prov.bad {
  background: var(--danger-soft);
}
.prov.bad .pi {
  color: var(--danger);
}
.pb {
  display: grid;
  gap: 4px;
  min-width: 0;
}
.pt {
  font-weight: var(--weight-strong);
  overflow-wrap: anywhere;
}
.pd {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.source { overflow-wrap: anywhere; }
.pb a { color: var(--accent); text-decoration: underline; text-underline-offset: 2px; }
.build-details { min-width: 0; font-size: var(--t-xs); color: var(--ink-muted); }
.build-details summary { cursor: pointer; }
.build-details .pd { margin-top: 6px; overflow-wrap: anywhere; }
.facts {
  display: grid;
  gap: 4px;
  margin: 6px 0 0;
  padding: 0;
  list-style: none;
  font-size: var(--t-s);
}
.fact {
  display: flex;
  align-items: baseline;
  gap: 6px;
  overflow-wrap: anywhere;
}
.fact :deep(svg) {
  flex: none;
  align-self: center;
}
.fact.warn {
  color: color-mix(in oklab, var(--warn, var(--danger)) 70%, var(--ink));
  font-weight: var(--weight-strong);
}
.claimed {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  overflow-wrap: anywhere;
}
.ck {
  font-weight: var(--weight-strong);
}
.cn {
  font-style: italic;
}
</style>
