<script setup lang="ts">
import { computed } from 'vue'
import Icon from '../Icon.vue'
import { trustTier, type Provenance } from '@/plugins/types'

// Trust is shown by *tier* (runewatt-pkg TrustTier). The publisher shown is the key that signed
// the package; what the manifest says about its author and repository is labeled "claimed",
// because whoever packs the plugin writes those fields (v0.1 review L4).
const props = defineProps<{ provenance: Provenance; compact?: boolean }>()
const short = (d: string) => d.replace('sha256:', '').slice(0, 12)
const tier = computed(() => trustTier(props.provenance))
const logIndex = computed(() => props.provenance.transparency_log_index ?? props.provenance.log_index)
const ok = computed(() => tier.value === 'verified' || tier.value === 'signed')
const badge = computed(() => ({ verified: 'Verified build', signed: 'Signed', community: 'Community', sideloaded: 'Unverified' })[tier.value])
const claimed = computed(() => {
  const p = props.provenance
  if (!p.claimed_author && !p.claimed_repo) return ''
  return [p.claimed_author, p.claimed_repo].filter(Boolean).join(', ')
})
</script>

<template>
  <div v-if="compact" class="badge" :class="ok ? 'ok' : tier === 'community' ? 'warn' : 'bad'" :title="provenance.label ?? badge">
    <Icon :name="ok ? 'shieldCheck' : 'shieldAlert'" :size="15" />
    {{ badge }}
  </div>
  <div v-else class="prov" :class="ok ? 'ok' : 'bad'">
    <Icon :name="ok ? 'shieldCheck' : 'shieldAlert'" :size="22" class="pi" />
    <div class="pb">
      <template v-if="tier === 'verified'">
        <p class="pt">Verified build from {{ provenance.source_repo }}</p>
        <p class="pd">
          Built by <code>{{ provenance.workflow ?? 'its release workflow' }}</code><template v-if="provenance.commit"> at commit {{ provenance.commit.slice(0, 7) }}</template><template v-if="logIndex != null">, recorded in the public transparency log (entry {{ logIndex.toLocaleString() }})</template>.
          The package must match digest {{ short(provenance.digest) }}.
        </p>
      </template>
      <template v-else-if="tier === 'signed'">
        <p class="pt">Signed by {{ provenance.signer }}</p>
        <p class="pd">A publisher key you trust signed this exact package (digest {{ short(provenance.digest) }}). There is no verified link to its source code.</p>
      </template>
      <template v-else-if="tier === 'community'">
        <p class="pt">Community listing, not verified</p>
        <p class="pd">Listed in a catalog you trust, but neither signed by a key you trust nor built by a verified workflow. The sandbox still applies.</p>
      </template>
      <template v-else>
        <p class="pt">Runewatt can't tell who built this</p>
        <p class="pd">It isn't signed by a key you trust, so there's no link back to its publisher or source code. The sandbox still applies, but only install it if you trust where it came from.</p>
      </template>
      <p v-if="claimed && tier !== 'verified'" class="claimed"><span class="ck">Claims to be from:</span> {{ claimed }} <span class="cn">(not verified)</span></p>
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
