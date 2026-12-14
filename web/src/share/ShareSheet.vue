<script setup lang="ts">
import SecretValue from '@/components/settings/SecretValue.vue'
import { computed, ref, watch } from 'vue'
import Sheet from '@/components/Sheet.vue'
import Icon from '@/components/Icon.vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import { useHass } from '@/stores/hass'
import { useTokens } from '@/stores/tokens'
import { useDashboards } from '@/dashboards/store'
import { ICONS, type IconName } from '@/components/icons'
import { relative } from '@/utils/time'
import { t as tr, type Key } from '@/i18n'
import { useBusy, vBusy } from '@/composables/busy'
import { buildShareUrl, MAX_SHARED_DASHBOARDS, sharedDashboards, shareScope } from './link'

// Share dashboards by link: no sign-in, only the dashboards picked, revocable.
const props = defineProps<{ open: boolean; dashboardId: string; title: string; generated: boolean }>()
const emit = defineEmits<{ close: [] }>()
const hass = useHass()
const tokens = useTokens()
const dashboards = useDashboards()

const EXPIRY: { days: number | 'never'; label: Key }[] = [
  { days: 1, label: 'ss.tomorrow' },
  { days: 7, label: 'ss.week' },
  { days: 30, label: 'ss.days30' },
  { days: 365, label: 'ss.year' },
  { days: 'never', label: 'ss.never' },
]

const name = ref(tr('ss.default_name'))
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
const iconOf = (n?: string | null): IconName => (n && (n in ICONS || n.includes(':')) ? (n as IconName) : 'dashboard')
function toggle(id: string) {
  const on = picked.value.includes(id)
  if (on && picked.value.length === 1) return
  if (!on && picked.value.length >= MAX_SHARED_DASHBOARDS) return
  picked.value = on ? picked.value.filter((x) => x !== id) : [...picked.value, id]
}
// Making a link, or turning one off, shows on the button pressed until the server answers.
const busy = useBusy()
const created = ref<{ url: string; name: string } | null>(null)
const confirming = ref<string | null>(null)

const pinOk = computed(() => pin.value === '' || /^\d{4,8}$/.test(pin.value))
const canCreate = computed(() => name.value.trim().length > 0 && pinOk.value && ordered.value.length > 0)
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
    name.value = tr('ss.default_name')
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
  const res = await busy.run('create', () =>
    tokens.create({
      name: name.value.trim(),
      kind: 'share',
      scopes: ordered.value.map((id) => shareScope(id, control.value)),
      expires_in_days: days.value,
      ...(control.value && pin.value ? { pin: pin.value } : {}),
    }),
  )
  if (!res) return
  const server = hass.httpSession()?.baseUrl ?? null
  created.value = { url: buildShareUrl(location.origin, res.token, server), name: res.record.name }
}

async function nativeShare() {
  if (!created.value) return
  await navigator.share({ title: props.title, text: tr('ss.native_text', { title: props.title }), url: created.value.url }).catch(() => {})
}

function turnOff(id: string) {
  return busy.run(`off:${id}`, async () => {
    if (await tokens.revoke(id)) confirming.value = null
  })
}

function describe(t: { scopes: string[]; pin?: boolean }): string {
  const ds = sharedDashboards(t.scopes)
  const what = ds.some((d) => d.control) ? tr(t.pin ? 'ss.control_pin' : 'ss.control') : tr('ss.view')
  const others = ds.filter((d) => d.dashboardId !== props.dashboardId).map((d) => titleOf(d.dashboardId))
  return others.length ? tr('ss.also', { what, others: others.join(', ') }) : what
}
</script>

<template>
  <Sheet :open="open" labelledby="share-title" width="520px" @close="emit('close')">
    <div class="sheet">
      <div class="sheet-header">
        <h2 id="share-title">{{ tr('ss.title', { title }) }}</h2>
        <button class="icon-btn" type="button" :aria-label="tr('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>

      <p v-if="generated" class="note">
        <Icon name="alert" :size="18" />
        <span>{{ tr('ss.generated') }}</span>
      </p>

      <template v-else-if="created">
        <div class="done">
          <p class="ok"><Icon name="check" :size="18" /> {{ tr('ss.ready', { name: created.name }) }}</p>
          <SecretValue class="url" :value="created.url" :label="tr('ss.link')" />
          <div class="row">
            <CopyButton :text="created.url" :label="tr('ss.copy_link')" primary />
            <button v-if="canNativeShare" class="btn" type="button" @click="nativeShare"><Icon name="share" :size="18" /> {{ tr('db.share') }}</button>
          </div>
          <p class="muted">{{ tr('ss.once') }}</p>
          <button class="btn btn-ghost btn-small another" type="button" @click="created = null">{{ tr('ss.another') }}</button>
        </div>
      </template>

      <form v-else class="make" @submit.prevent="create">
        <p class="muted">{{ ordered.length > 1 ? tr('ss.anyone_many', { count: ordered.length }) : tr('ss.anyone_one') }}</p>
        <label class="field">
          <span>{{ tr('ss.who') }}</span>
          <input v-model="name" class="input" maxlength="64" :placeholder="tr('ss.who_ph')" data-autofocus />
        </label>
        <fieldset v-if="pickable.length > 1" class="field dashes">
          <legend>{{ tr('nav.dashboards') }}</legend>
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
          <small class="muted">{{ ordered.length > 1 ? tr('ss.menu_first', { title: titleOf(ordered[0]!) }) : tr('ss.pick_more') }}</small>
        </fieldset>
        <fieldset class="seg" :aria-label="tr('ss.can_do')">
          <label :class="{ on: !control }">
            <input v-model="control" type="radio" :value="false" />
            <Icon name="eye" :size="18" />
            <span><b>{{ tr('ss.view') }}</b><small>{{ tr('ss.view_sub') }}</small></span>
          </label>
          <label :class="{ on: control }">
            <input v-model="control" type="radio" :value="true" />
            <Icon name="power" :size="18" />
            <span><b>{{ tr('ss.control') }}</b><small>{{ tr(ordered.length > 1 ? 'ss.control_sub_many' : 'ss.control_sub_one') }}</small></span>
          </label>
        </fieldset>
        <label v-if="control" class="field">
          <span>{{ tr('ss.pin') }}</span>
          <input class="input" :value="pin" inputmode="numeric" autocomplete="off" maxlength="8" :placeholder="tr('ss.pin_ph')" :aria-invalid="!pinOk" aria-describedby="pin-hint" @input="onPin" />
          <small id="pin-hint" :class="pinOk ? 'muted' : 'bad'">
            {{ pinOk ? tr('ss.pin_hint') : tr('ss.pin_bad') }}
          </small>
        </label>
        <label class="field">
          <span>{{ tr('ss.stops') }}</span>
          <select v-model="days" class="input">
            <option v-for="e in EXPIRY" :key="e.days" :value="e.days">{{ tr(e.label) }}</option>
          </select>
        </label>
        <button class="btn btn-primary" type="submit" :disabled="!canCreate" v-busy="busy.is('create')"><Icon name="link" :size="18" /> {{ tr('ss.create') }}</button>
      </form>

      <section v-if="!generated" class="links" aria-labelledby="links-title">
        <h3 id="links-title">{{ tr('ss.links') }}</h3>
        <p v-if="!links.length" class="muted">{{ tr('ss.no_links') }}</p>
        <ul v-else>
          <li v-for="t in links" :key="t.id">
            <div class="info">
              <b>{{ t.name }}</b>
              <small>{{ describe(t) }}</small>
              <small>{{ t.expires_at ? tr('ss.stops_when', { when: relative(t.expires_at, '') }) : tr('ss.never_stops') }} ·{{ t.last_used_at ? tr('ss.used', { when: relative(t.last_used_at, '') }) : tr('ss.not_used') }}</small>
            </div>
            <template v-if="confirming === t.id">
              <button class="btn btn-small btn-ghost" type="button" @click="confirming = null">{{ tr('ss.keep') }}</button>
              <button class="btn btn-small btn-danger" type="button" v-busy="busy.is(`off:${t.id}`)" @click="turnOff(t.id)">{{ tr('ss.turn_off') }}</button>
            </template>
            <button v-else class="btn btn-small" type="button" :aria-label="tr('ss.turn_off_for', { name: t.name })" @click="confirming = t.id">{{ tr('ss.turn_off') }}</button>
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
.sheet-header {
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
  font-weight: var(--weight-strong);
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
  font-weight: var(--weight-strong);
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
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  border: 1.5px solid transparent;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.chip[aria-pressed='true'] {
  border-color: var(--selection);
  color: var(--ink);
}
.chip[aria-pressed='true'] :deep(svg) {
  color: var(--selection);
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
  font-weight: var(--weight-strong);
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
