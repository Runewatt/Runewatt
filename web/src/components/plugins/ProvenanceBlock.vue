<script setup lang="ts">
import { computed } from 'vue'
import Icon from '../Icon.vue'
import NewPip from '../NewPip.vue'
import { locale, slotted, t, type Key } from '@/i18n'
import { trustTier, type Provenance, type TrustTier } from '@/plugins/types'

// Trust is shown by *tier* (runewatt-pkg TrustTier). The publisher shown is the key that signed
// the package; what the manifest says about its author and repository is labeled "claimed",
// because whoever packs the plugin writes those fields (v0.1 review L4).
const props = defineProps<{ provenance: Provenance; compact?: boolean }>()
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
/** How it was built, cut at `{workflow}` so the workflow can render as code: commit and log entry filled in. */
const built = computed(() => {
  const p = props.provenance
  const commit = p.commit ? t('pb.at_commit', { sha: p.commit.slice(0, 7) }) : ''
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
        <p class="pt">{{ tier === 'verified' ? t('pb.verified_t', { repo: provenance.source_repo ?? '' }) : t('pb.repo_t', { repo: provenance.github_repo ?? provenance.source_repo ?? '' }) }}<NewPip v-if="tier === 'verified'" id="verified-plugins" /></p>
        <p class="pd">
          <template v-for="(part, i) in built" :key="i"
            ><code v-if="part.slot === 'workflow'">{{ workflow }}</code
            ><template v-else>{{ part.text }}</template></template
          >
          {{ tier === 'verified' ? t('pb.v_digest', { digest: short(provenance.digest) }) : t('pb.r_more') }}
        </p>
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
    </div>
  </div>
</template>

<style scoped>
.badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: var(--t-xs);
  font-weight: 700;
  padding: 3px 9px 3px 7px;
  border-radius: 99px;
}
.badge.ok {
  background: var(--on-soft);
  color: var(--on);
}
.badge.warn {
  background: var(--warn-soft, var(--danger-soft));
  color: var(--warn, var(--danger));
}
.badge.bad {
  background: var(--danger-soft);
  color: var(--danger);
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
  font-weight: 700;
  overflow-wrap: anywhere;
}
.pd {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.claimed {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  overflow-wrap: anywhere;
}
.ck {
  font-weight: 700;
}
.cn {
  font-style: italic;
}
</style>
