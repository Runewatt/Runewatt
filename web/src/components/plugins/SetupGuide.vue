<script setup lang="ts">
// A plugin's setup steps and links (docs/plugin-setup.md): the steps numbered, each link a
// button with its destination host beside it, and a QR code of the address on request, made
// here in the browser. Nothing is fetched or opened until someone clicks or scans: links open
// in a new tab with no referrer and no access back to this page. A link whose host comes from
// a setting shows disabled until that setting holds a plain host name or address.
import { computed, ref } from 'vue'
import { t } from '@/i18n'
import type { ConfigSecrets, JsonSchema, PluginSetup } from '@/plugins/types'
import { showLink } from '@/plugins/setupLinks'
import { qrMatrix, qrPath } from '@/utils/qr'
import Icon from '../Icon.vue'
import NewPip from '@/components/NewPip.vue'

const props = defineProps<{ setup: PluginSetup; config?: Record<string, unknown>; secrets?: ConfigSecrets; schema?: JsonSchema; compact?: boolean }>()

const steps = computed(() => (props.setup.steps ?? []).filter((s) => typeof s === 'string' && s.trim()).slice(0, 8))
const links = computed(() =>
  (props.setup.links ?? []).slice(0, 4).flatMap((l) => {
    const shown = showLink(l, props.config, props.secrets, (field) => props.schema?.properties?.[field]?.title?.trim() || field)
    return shown ? [shown] : []
  }),
)
const open = ref<number | null>(null)
const qr = computed(() => {
  const href = open.value === null ? null : links.value[open.value]?.href
  const matrix = href ? qrMatrix(href, 'M') : null
  return matrix && { path: qrPath(matrix), size: matrix.length + 8 }
})
</script>

<template>
  <div v-if="steps.length || links.length" class="guide" :class="{ compact }" data-testid="setup-guide">
    <ol v-if="steps.length" class="steps" data-testid="setup-steps">
      <li v-for="(s, i) in steps" :key="i">{{ s }}</li>
    </ol>
    <ul v-if="links.length" class="links">
      <li v-for="(l, i) in links" :key="i" class="link" data-testid="setup-link">
        <div class="row">
          <a v-if="l.href" class="btn btn-small" :href="l.href" target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer" data-testid="setup-link-open">
            <Icon name="external" :size="16" />{{ l.title }}
          </a>
          <button v-else type="button" class="btn btn-small" disabled data-testid="setup-link-open">
            <Icon name="external" :size="16" />{{ l.title }}
          </button>
          <span v-if="l.href" class="host" data-testid="setup-link-host">{{ l.host }}</span>
          <button v-if="l.qr && l.href" type="button" class="btn btn-ghost btn-small" :aria-expanded="open === i" data-testid="setup-link-qr-toggle" @click="open = open === i ? null : i">
            <Icon name="qr" :size="16" />{{ open === i ? t('setup.link_qr_hide') : t('setup.link_qr_show') }}
          </button>
          <NewPip v-if="i === 0 && !compact" id="setup-links" />
        </div>
        <p v-if="!l.href" class="hint" data-testid="setup-link-needs">{{ t('setup.link_needs', { field: l.needs ?? '' }) }}</p>
        <figure v-if="open === i && qr && l.href" class="qr">
          <svg :viewBox="`0 0 ${qr.size} ${qr.size}`" role="img" :aria-label="t('setup.link_qr', { host: l.host })" shape-rendering="crispEdges" data-testid="setup-link-qr">
            <rect :width="qr.size" :height="qr.size" fill="#fff" /><path :d="qr.path" fill="#000" />
          </svg>
          <figcaption>{{ t('setup.link_scan', { host: l.host }) }}</figcaption>
        </figure>
      </li>
    </ul>
  </div>
</template>

<style scoped>
.guide { display: grid; gap: 12px; min-width: 0; }
.steps { margin: 0; padding-left: 1.6em; display: grid; gap: 6px; font-size: var(--t-s); line-height: 1.5; }
.steps li::marker { font-weight: 700; color: var(--ink-muted); }
.links { list-style: none; margin: 0; padding: 0; display: grid; gap: 10px; }
.link { display: grid; gap: 8px; min-width: 0; }
.row { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; min-width: 0; }
.row .btn { white-space: normal; text-align: start; }
.host { font-size: var(--t-s); color: var(--ink-muted); font-variant-numeric: tabular-nums; word-break: break-all; }
.hint { margin: 0; font-size: var(--t-xs); color: var(--ink-muted); }
.qr { margin: 0; display: grid; gap: 6px; justify-items: start; }
/* Big enough to scan across a room on a wall screen, never wider than a phone allows. */
.qr svg { width: clamp(160px, 32vmin, 320px); height: auto; aspect-ratio: 1; max-width: 100%; border-radius: 8px; }
.qr figcaption { font-size: var(--t-xs); color: var(--ink-muted); }
.compact { padding: 12px 14px; border-radius: var(--radius-m); background: var(--surface-2); }
</style>
