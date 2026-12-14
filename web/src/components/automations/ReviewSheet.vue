<script setup lang="ts">
// Reviewing someone else's work before it runs: a draft proposed with automations:propose (an
// agent, usually), or a pending version saved over a live automation. Says what it does in
// plain sentences, shows the permissions it would run with as a consent sheet, and (for a
// change) what changed.
import { computed, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import Sheet from '@/components/Sheet.vue'
import ScopeChip from '@/components/settings/ScopeChip.vue'
import type { AutomationDetail, AutomationDoc, Problem } from '@/automations/types'
import { ago, blocks, describe, lineDiff, pretty, type Section } from '@/automations/model'
import { tokenRisk } from '@/tokens/model'
import { slotted, t, type Key } from '@/i18n'
import { useAutomations } from '@/stores/automations'
import { useHass } from '@/stores/hass'
import { useBusy, vBusy } from '@/composables/busy'

const props = defineProps<{ id: string | null }>()
const emit = defineEmits<{ close: []; done: [] }>()
const store = useAutomations()
const hass = useHass()

const detail = ref<AutomationDetail | null>(null)
const error = ref('')
const busy = useBusy()
const scopes = ref<string[]>([])
const missing = ref<string[]>([])
const problems = ref<Problem[]>([])
const showDiff = ref(true)

const name = (id: string) => {
  const e = hass.entities[id]
  return (e?.attributes.friendly_name as string | undefined) ?? id
}

watch(
  () => props.id,
  async (id) => {
    detail.value = null
    error.value = ''
    problems.value = []
    if (!id) return
    try {
      detail.value = await store.get(id)
      const doc = reviewed.value
      if (doc) {
        const v = await store.validate(doc)
        scopes.value = v?.scopes ?? detail.value.scopes
        missing.value = v?.missing_scopes ?? []
        problems.value = v?.problems ?? []
      }
    } catch (e) {
      error.value = e instanceof Error ? e.message : String(e)
    }
  },
  { immediate: true },
)

/** A change to review (a pending version), or a whole proposed draft. */
const isChange = computed(() => !!detail.value?.pending?.visible && !!detail.value.pending.config)
const reviewed = computed<AutomationDoc | null>(() => (isChange.value ? detail.value!.pending!.config! : detail.value?.config) ?? null)
const by = computed(() => (isChange.value ? detail.value?.pending?.edited : detail.value?.edited))
const errors = computed(() => problems.value.filter((p) => p.severity === 'error'))
const risk = computed(() => tokenRisk(scopes.value))
const diff = computed(() => (isChange.value && detail.value?.config ? lineDiff(pretty(detail.value.config), pretty(reviewed.value)) : []))
const changed = computed(() => diff.value.filter((l) => l.op !== ' ').length)
const VIA: Record<string, Key> = { mcp: 'rv.via_mcp', rest: 'rv.via_rest', websocket: 'rv.via_websocket', automation: 'rv.via_automation' }
const via = (v: string) => (VIA[v] ? t(VIA[v]) : v)
const sections: { key: Section; title: Key; none: Key }[] = [
  { key: 'triggers', title: 'atc.when', none: 'rv.by_hand_only' },
  { key: 'conditions', title: 'atc.and_if', none: 'rv.always' },
  { key: 'actions', title: 'atc.then', none: 'rv.nothing' },
]

function approve() {
  const d = detail.value
  if (!d || !reviewed.value || busy.any.value) return
  return busy.run('approve', async () => {
    if (isChange.value) {
      // Saving the pending version as yourself makes it live (with your permissions).
      const r = await store.save({ ...reviewed.value!, id: d.id })
      if (!r) return
      if (!r.live) {
        problems.value = r.problems
        error.value = r.message
        return
      }
      if (d.proposed) await store.setEnabled(d.id, true, t('rv.approved'))
    } else if (!(await store.setEnabled(d.id, true, t('rv.approved')))) return
    emit('done')
  })
}

function reject() {
  const d = detail.value
  if (!d || busy.any.value) return
  return busy.run('reject', async () => {
    const ok = isChange.value ? await store.discardPending(d.id) : await store.remove(d.id)
    if (ok) emit('done')
  })
}
</script>

<template>
  <Sheet :open="!!id" labelledby="review-title" width="620px" @close="emit('close')">
    <div class="review">
      <div class="top">
        <div>
          <p class="eyebrow">{{ isChange ? t('rv.change') : t('rv.new') }}</p>
          <h2 id="review-title">{{ reviewed?.alias || id }}</h2>
          <p v-if="by" class="sub">
            <template v-for="(p, i) in slotted(t('rv.from', { token: by.token_name, via: via(by.via), when: ago(by.at) }))" :key="i">
              <strong v-if="p.slot === 'user'">{{ by.user_name }}</strong>
              <template v-else>{{ p.text }}</template>
            </template>
          </p>
        </div>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>

      <p v-if="error" class="err" role="alert"><Icon name="alert" :size="16" />{{ error }}</p>
      <p v-if="!detail && !error" class="muted">{{ t('gen.loading') }}</p>
      <p v-else-if="detail && !reviewed" class="muted">{{ t('rv.hidden') }}</p>

      <template v-if="reviewed">
        <p v-if="reviewed.description" class="desc">{{ reviewed.description }}</p>

        <section class="does" aria-labelledby="does-h">
          <h3 id="does-h">{{ t('rv.does') }}</h3>
          <div v-for="s in sections" :key="s.key" class="sec">
            <span class="sec-title">{{ t(s.title) }}</span>
            <ul v-if="blocks(reviewed, s.key).length">
              <li v-for="(b, i) in blocks(reviewed, s.key)" :key="i">{{ describe(s.key, b, name) }}</li>
            </ul>
            <p v-else class="muted">{{ t(s.none) }}</p>
          </div>
        </section>

        <section class="perms" :data-risk="risk" aria-labelledby="perm-h">
          <h3 id="perm-h"><Icon name="shield" :size="18" />{{ t('rv.perms') }}</h3>
          <p class="muted">{{ t('rv.perms_hint') }}</p>
          <div class="chips">
            <ScopeChip v-for="s in scopes" :key="s" :scope="s" />
            <span v-if="!scopes.length" class="muted">{{ t('rv.none') }}</span>
          </div>
          <p v-if="missing.length" class="err"><Icon name="alert" :size="16" />{{ t('rv.lacks', { scopes: missing.join(', ') }) }}</p>
        </section>

        <section v-if="errors.length" class="probs" aria-labelledby="prob-h">
          <h3 id="prob-h">{{ t('rv.to_fix', { count: errors.length }) }}</h3>
          <ul>
            <li v-for="p in errors" :key="p.path + p.message"><code>{{ p.path || '/' }}</code> {{ p.message }}</li>
          </ul>
        </section>

        <section v-if="isChange && diff.length" class="diff" aria-labelledby="diff-h">
          <h3 id="diff-h">
            {{ t('rv.changed') }} <span class="muted">{{ t('rv.lines', { count: changed }) }}</span>
            <button type="button" class="btn btn-small btn-ghost" @click="showDiff = !showDiff">{{ showDiff ? t('rv.hide') : t('rv.show') }}</button>
          </h3>
          <pre v-if="showDiff" class="lines"><span v-for="(l, i) in diff" :key="i" :data-op="l.op">{{ l.op }} {{ l.text }}
</span></pre>
        </section>
      </template>

      <footer class="foot">
        <RouterLink v-if="id" :to="`/automations/${id}`" class="btn btn-small btn-ghost" @click="emit('close')"><Icon name="edit" :size="16" />{{ t('rv.open') }}</RouterLink>
        <span class="grow"></span>
        <button v-busy="busy.is('reject')" type="button" class="btn" :disabled="!detail || busy.is('approve')" @click="reject">{{ isChange ? t('rv.discard') : t('rv.delete_draft') }}</button>
        <button v-busy="busy.is('approve')" type="button" class="btn btn-primary" :disabled="busy.is('reject') || !reviewed || errors.length > 0 || missing.length > 0" data-autofocus @click="approve">
          <Icon name="check" :size="16" />{{ isChange ? t('rv.make_live') : t('rv.approve') }}
        </button>
      </footer>
    </div>
  </Sheet>
</template>

<style scoped>
.review {
  display: grid;
  gap: 18px;
  padding: 22px 24px 0;
}
.top {
  display: flex;
  justify-content: space-between;
  gap: 16px;
}
.eyebrow {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--accent);
}
.top h2 {
  font-size: var(--t-2xl);
  font-stretch: 85%;
}
.sub,
.muted {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.icon-btn {
  width: 40px;
  height: 40px;
  display: grid;
  place-items: center;
  border-radius: var(--radius-pill);
  flex: none;
}
.icon-btn:hover {
  background: var(--surface-2);
}
.desc {
  font-size: var(--t-m);
}
h3 {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: var(--t-m);
  margin-bottom: 8px;
}
.does {
  display: grid;
  gap: 10px;
  padding: 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
}
.sec {
  display: grid;
  grid-template-columns: 70px 1fr;
  gap: 10px;
}
.sec-title {
  font-weight: var(--weight-strong);
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.sec ul {
  margin: 0;
  padding-left: 18px;
  display: grid;
  gap: 4px;
}
.perms {
  padding: 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  box-shadow: inset 4px 0 0 var(--on);
}
.perms[data-risk='review'] {
  box-shadow: inset 4px 0 0 var(--warn);
}
.perms[data-risk='high'] {
  box-shadow: inset 4px 0 0 var(--danger);
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 10px;
}
.probs {
  padding: 14px 16px;
  border-radius: var(--radius-m);
  background: var(--danger-soft);
}
.probs ul {
  margin: 0;
  padding-left: 18px;
  font-size: var(--t-s);
}
.err {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--danger);
  font-size: var(--t-s);
  margin-top: 8px;
}
.diff h3 .btn {
  margin-left: auto;
}
.lines {
  margin: 0;
  padding: 10px 0;
  border-radius: var(--radius-s);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  font-size: var(--t-xs);
  max-height: 320px;
  overflow: auto;
}
.lines span {
  display: block;
  padding: 0 12px;
  white-space: pre-wrap;
}
.lines span[data-op='+'] {
  background: color-mix(in oklab, var(--on) 16%, transparent);
}
.lines span[data-op='-'] {
  background: var(--danger-soft);
}
.foot {
  position: sticky;
  bottom: 0;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  padding: 14px 0 18px;
  background: linear-gradient(to bottom, transparent, var(--bg) 30%);
}
.grow {
  flex: 1;
}
</style>
