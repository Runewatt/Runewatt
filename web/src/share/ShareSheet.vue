<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Sheet from '@/components/Sheet.vue'
import Icon from '@/components/Icon.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import { useHass } from '@/stores/hass'
import { useTokens } from '@/stores/tokens'
import { useDashboards } from '@/dashboards/store'
import { ICONS, type IconName } from '@/components/icons'
import { relative } from '@/utils/time'
import { buildShareUrl, MAX_SHARED_DASHBOARDS, sharedDashboards, shareScope } from './link'

// Share dashboards by link: no sign-in, only the dashboards picked, revocable.
const props = defineProps<{ open: boolean; dashboardId: string; title: string; generated: boolean }>()
const emit = defineEmits<{ close: [] }>()
const hass = useHass()
const tokens = useTokens()
const dashboards = useDashboards()

const EXPIRY: { days: number | 'never'; label: string }[] = [
  { days: 1, label: 'Tomorrow' },
  { days: 7, label: 'In a week' },
  { days: 30, label: 'In 30 days' },
  { days: 365, label: 'In a year' },
  { days: 'never', label: 'Never, until I turn it off' },
]

const name = ref('Guests')
const control = ref(false)
const pin = ref('')
const days = ref<number | 'never'>(7)
// Which dashboards the link opens. Unsaved (automatic) dashboards have nothing to share.
const picked = ref<string[]>([])
const pickable = computed(() => {
  const all = dashboards.list.filter((d) => !d.generated)
  return [...all.filter((d) => d.dashboard_id === props.dashboardId), ...all.filter((d) => d.dashboard_id !== props.dashboardId)]
})
// This dashboard first (it opens at the link), then the rest in menu order.
const ordered = computed(() => {
  const rest = pickable.value.map((d) => d.dashboard_id).filter((id) => id !== props.dashboardId && picked.value.includes(id))
  return [...(picked.value.includes(props.dashboardId) ? [props.dashboardId] : []), ...rest]
})
const titleOf = (id: string) => dashboards.list.find((d) => d.dashboard_id === id)?.title ?? id
const iconOf = (n?: string | null): IconName => (n && n in ICONS ? (n as IconName) : 'dashboard')
function toggle(id: string) {
  const on = picked.value.includes(id)
  if (on && picked.value.length === 1) return
  if (!on && picked.value.length >= MAX_SHARED_DASHBOARDS) return
  picked.value = on ? picked.value.filter((x) => x !== id) : [...picked.value, id]
}
const busy = ref(false)
const created = ref<{ url: string; name: string } | null>(null)
const confirming = ref<string | null>(null)

const pinOk = computed(() => pin.value === '' || /^\d{4,8}$/.test(pin.value))
const canCreate = computed(() => name.value.trim().length > 0 && pinOk.value && ordered.value.length > 0 && !busy.value)
const links = computed(() =>
  tokens.list
    .filter((t) => t.kind === 'share' && sharedDashboards(t.scopes).some((d) => d.dashboardId === props.dashboardId))
    .filter((t) => !t.expires_at || Date.parse(t.expires_at) > Date.now())
    .sort((a, b) => b.created_at.localeCompare(a.created_at)),
)
const canNativeShare = typeof navigator !== 'undefined' && 'share' in navigator

watch(
  () => props.open,
  (o) => {
    if (!o) return
    created.value = null
    confirming.value = null
    name.value = 'Guests'
    control.value = false
    pin.value = ''
    days.value = 7
    picked.value = [props.dashboardId]
    void tokens.refresh()
    if (dashboards.supported === null) void dashboards.refreshList()
  },
)

function onPin(e: Event) {
  pin.value = (e.target as HTMLInputElement).value.replace(/\D/g, '').slice(0, 8)
}

async function create() {
  if (!canCreate.value) return
  busy.value = true
  const res = await tokens.create({
    name: name.value.trim(),
    kind: 'share',
    scopes: ordered.value.map((id) => shareScope(id, control.value)),
    expires_in_days: days.value,
    ...(control.value && pin.value ? { pin: pin.value } : {}),
  })
  busy.value = false
  if (!res) return
  const server = hass.httpSession()?.baseUrl ?? null
  created.value = { url: buildShareUrl(location.origin, res.token, server), name: res.record.name }
}

async function nativeShare() {
  if (!created.value) return
  await navigator.share({ title: props.title, text: `${props.title} on Runewatt`, url: created.value.url }).catch(() => {})
}

async function turnOff(id: string) {
  if (await tokens.revoke(id)) confirming.value = null
}

function describe(t: { scopes: string[]; pin?: boolean }): string {
  const ds = sharedDashboards(t.scopes)
  const what = ds.some((d) => d.control) ? (t.pin ? 'Controls work · PIN for locks and doors' : 'Controls work') : 'View only'
  const others = ds.filter((d) => d.dashboardId !== props.dashboardId).map((d) => titleOf(d.dashboardId))
  return others.length ? `${what} · also ${others.join(', ')}` : what
}
</script>

<template>
  <Sheet :open="open" labelledby="share-title" width="520px" @close="emit('close')">
    <div class="sheet">
      <header>
        <h2 id="share-title">Share “{{ title }}”</h2>
        <button class="icon-btn" type="button" aria-label="Close" @click="emit('close')"><Icon name="close" /></button>
      </header>

      <p v-if="generated" class="note">
        <Icon name="alert" :size="18" />
        <span>The automatic Home has no saved cards to share yet. Edit it and save (or make a new dashboard), then share that.</span>
      </p>

      <template v-else-if="created">
        <div class="done">
          <p class="ok"><Icon name="check" :size="18" /> Link for {{ created.name }} is ready</p>
          <input class="input url" :value="created.url" readonly aria-label="Share link" @focus="($event.target as HTMLInputElement).select()" />
          <div class="row">
            <CopyButton :text="created.url" label="Copy link" primary />
            <button v-if="canNativeShare" class="btn" type="button" @click="nativeShare"><Icon name="share" :size="18" /> Share…</button>
          </div>
          <p class="muted">Copy it now: Runewatt only shows a link once. You can turn it off below at any time.</p>
          <button class="btn btn-ghost btn-small another" type="button" @click="created = null">Make another link</button>
        </div>
      </template>

      <form v-else class="make" @submit.prevent="create">
        <p class="muted">
          Anyone with the link can open {{ ordered.length > 1 ? `these ${ordered.length} dashboards` : 'this dashboard' }} without signing in. They see only
          {{ ordered.length > 1 ? 'their' : 'its' }} cards, and it updates when you edit {{ ordered.length > 1 ? 'them' : 'it' }}.
        </p>
        <label class="field">
          <span>Who it’s for</span>
          <input v-model="name" class="input" maxlength="64" placeholder="e.g. Babysitter, Guests, Dog walker" data-autofocus />
        </label>
        <fieldset v-if="pickable.length > 1" class="field dashes">
          <legend>Dashboards</legend>
          <div class="chips">
            <button
              v-for="d in pickable"
              :key="d.dashboard_id"
              type="button"
              class="chip"
              :aria-pressed="picked.includes(d.dashboard_id)"
              @click="toggle(d.dashboard_id)"
            >
              <Icon :name="picked.includes(d.dashboard_id) ? 'check' : iconOf(d.icon)" :size="16" />
              {{ d.title }}
            </button>
          </div>
          <small class="muted">{{ ordered.length > 1 ? `They get a menu to switch between them. “${titleOf(ordered[0]!)}” opens first.` : 'Pick more to share several. They get a menu to switch between them.' }}</small>
        </fieldset>
        <fieldset class="seg" aria-label="What they can do">
          <label :class="{ on: !control }">
            <input v-model="control" type="radio" :value="false" />
            <Icon name="eye" :size="18" />
            <span><b>View only</b><small>See what’s on, nothing else</small></span>
          </label>
          <label :class="{ on: control }">
            <input v-model="control" type="radio" :value="true" />
            <Icon name="power" :size="18" />
            <span><b>Controls work</b><small>Use the switches on {{ ordered.length > 1 ? 'these dashboards' : 'this dashboard' }}</small></span>
          </label>
        </fieldset>
        <label v-if="control" class="field">
          <span>PIN for locks, alarms and doors (optional)</span>
          <input class="input" :value="pin" inputmode="numeric" autocomplete="off" maxlength="8" placeholder="4 to 8 digits" :aria-invalid="!pinOk" aria-describedby="pin-hint" @input="onPin" />
          <small id="pin-hint" :class="pinOk ? 'muted' : 'bad'">
            {{ pinOk ? 'Asked for before unlocking, disarming or opening a garage. Without a PIN those stay view-only.' : 'Use 4 to 8 digits.' }}
          </small>
        </label>
        <label class="field">
          <span>Link stops working</span>
          <select v-model="days" class="input">
            <option v-for="e in EXPIRY" :key="e.days" :value="e.days">{{ e.label }}</option>
          </select>
        </label>
        <button class="btn btn-primary" type="submit" :disabled="!canCreate"><Icon name="link" :size="18" /> Create link</button>
      </form>

      <section v-if="!generated" class="links" aria-labelledby="links-title">
        <h3 id="links-title">Links that open this dashboard</h3>
        <p v-if="!links.length" class="muted">No links yet.</p>
        <ul v-else>
          <li v-for="t in links" :key="t.id">
            <div class="info">
              <b>{{ t.name }}</b>
              <small>{{ describe(t) }}</small>
              <small>{{ t.expires_at ? `Stops ${relative(t.expires_at, '')}` : 'Never stops' }} ·{{ t.last_used_at ? `Used ${relative(t.last_used_at, '')}` : 'Not used yet' }}</small>
            </div>
            <template v-if="confirming === t.id">
              <button class="btn btn-small btn-ghost" type="button" @click="confirming = null">Keep</button>
              <button class="btn btn-small btn-danger" type="button" @click="turnOff(t.id)">Turn off</button>
            </template>
            <button v-else class="btn btn-small" type="button" :aria-label="`Turn off the link for ${t.name}`" @click="confirming = t.id">Turn off</button>
          </li>
        </ul>
      </section>
    </div>
  </Sheet>
</template>

<style scoped>
.sheet {
  display: grid;
  gap: 16px;
  padding: 24px;
}
header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
}
h2 {
  font-size: var(--t-xl);
  overflow-wrap: anywhere;
}
h3 {
  font-size: var(--t-m);
}
.muted {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.bad {
  color: var(--danger);
  font-size: var(--t-s);
  font-weight: 700;
}
.note {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  padding: 14px;
  border-radius: var(--radius-m);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.make,
.done {
  display: grid;
  gap: 14px;
}
.dashes {
  border: 0;
  padding: 0;
  margin: 0;
  display: grid;
  gap: 8px;
}
.dashes legend {
  padding: 0;
  margin-bottom: 8px;
  font-size: var(--t-s);
  color: var(--ink-muted);
  font-weight: 700;
}
.chips {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-height: 40px;
  padding: 0 14px;
  border-radius: 99px;
  background: var(--surface-2);
  border: 1.5px solid transparent;
  font-weight: 700;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.chip[aria-pressed='true'] {
  border-color: var(--accent);
  color: var(--ink);
}
.chip[aria-pressed='true'] :deep(svg) {
  color: var(--accent);
}
.seg {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
  border: 0;
  padding: 0;
  margin: 0;
}
.seg label {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  padding: 12px;
  min-height: 44px;
  border-radius: var(--radius-m);
  background: var(--surface-2);
  border: 1.5px solid transparent;
  cursor: pointer;
}
.seg label.on {
  border-color: var(--accent);
}
.seg label:focus-within {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
.seg input {
  position: absolute;
  opacity: 0;
  pointer-events: none;
}
.seg span {
  display: grid;
  gap: 2px;
}
.seg small {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.ok {
  display: flex;
  gap: 8px;
  align-items: center;
  font-weight: 700;
  color: var(--accent);
}
.url {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: var(--t-s);
}
.row {
  display: flex;
  gap: 10px;
  flex-wrap: wrap;
}
.another {
  justify-self: start;
}
.links {
  display: grid;
  gap: 10px;
  padding-top: 14px;
  border-top: 1px solid var(--line);
}
.links ul {
  list-style: none;
  display: grid;
  gap: 8px;
  padding: 0;
}
.links li {
  display: flex;
  gap: 8px;
  align-items: center;
  padding: 12px;
  border-radius: var(--radius-m);
  background: var(--surface-2);
}
.info {
  display: grid;
  gap: 2px;
  flex: 1;
  min-width: 0;
}
.info small {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
@media (max-width: 480px) {
  .seg {
    grid-template-columns: 1fr;
  }
}
</style>
