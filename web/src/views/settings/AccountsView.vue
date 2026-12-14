<script setup lang="ts">
// Settings › Accounts: your own account (change your password, or give yourself one), and for admins everyone who
// can use the home: add people, give them a password, make them an admin or a member, turn them off, remove them.
import { computed, onMounted, reactive, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import Sheet from '@/components/Sheet.vue'
import { markSeen } from '@/news'
import { deviceName, passkeyProblem } from '@/ha/passkeys'
import { MOBILE_APP_DOCS, PEOPLE_DOCS, REMOTE_ACCESS_DOCS } from '@/utils/docs'
import { useHass } from '@/stores/hass'
import { usePeople, type Person } from '@/stores/people'
import { isAdmin, MIN_PASSWORD, useAccounts, type Account, type Passkey } from '@/stores/accounts'
import { useToasts } from '@/stores/toasts'
import { useTokens } from '@/stores/tokens'
import { useBusy, vBusy } from '@/composables/busy'
import { locale, slotted, t as tr } from '@/i18n'

const accounts = useAccounts()
const toasts = useToasts()
const failed = ref<string | null>(null)
const persons = usePeople()
const hass = useHass()
const tokens = useTokens()
onMounted(() => {
  accounts.refresh().catch((e: unknown) => (failed.value = e instanceof Error ? e.message : String(e)))
  void accounts.refreshPasskeys()
  void persons.refresh()
  void tokens.refresh()
})

const mine = computed(() => accounts.list.find((a) => a.id === accounts.me?.id) ?? null)
const people = computed(() => accounts.list.filter((a) => !a.system_generated))

/** A new password typed twice; answers what's wrong with it, if anything. */
function passwordProblem(p: string, again: string): string | null {
  if ([...p].length < MIN_PASSWORD) return tr('ac.e_short', { min: MIN_PASSWORD })
  if (p !== again) return tr('ac.e_differ')
  return null
}

// ---- your account ----
const own = reactive({ username: '', current: '', next: '', again: '', busy: false, error: null as string | null, done: null as string | null, changed: false })

async function changeOwn() {
  own.error = passwordProblem(own.next, own.again)
  own.done = null
  own.changed = false
  if (own.error || own.busy) return
  own.busy = true
  own.error = await accounts.changeOwnPassword(own.current, own.next)
  own.busy = false
  if (!own.error) {
    own.current = own.next = own.again = ''
    own.done = tr('ac.changed')
    own.changed = true
  }
}

/** The owner starts with only the access token printed on first start: give yourself a username and password. */
async function giveMyself() {
  const me = mine.value
  if (!me || own.busy) return
  own.error = passwordProblem(own.next, own.again)
  own.done = null
  if (own.error) return
  own.busy = true
  own.error = await accounts.setPassword(me, own.next, own.username)
  own.busy = false
  if (!own.error) {
    markSeen('accounts')
    own.next = own.again = ''
    own.done = tr('ac.done_signin', { username: own.username.trim().toLowerCase() })
  }
}

// ---- the first-run token ----
/** The server names it so when it makes the owner (`AuthStore::ensure_owner`). */
const FIRST_RUN_TOKEN = 'initial owner token'
/** The token printed on first start never expires: once the owner can sign in another way, offer to revoke it. */
const firstRun = computed(() => {
  const me = accounts.me
  if (!me?.is_owner || !(me.hasPassword || accounts.passkeys.length)) return null
  return tokens.list.find((t) => t.name === FIRST_RUN_TOKEN && t.created_by === me.id && !t.parent_id) ?? null
})
const firstRunConfirm = ref(false)
/** Revoking the first-run token and renaming or removing a passkey, while the server answers. */
const work = useBusy()
async function revokeFirstRun() {
  const t = firstRun.value
  if (t && (await tokens.revoke(t.id))) firstRunConfirm.value = false
}

// ---- your passkeys ----
/** Why this page can't make a passkey, if it can't. */
const passkeyWhyNot = computed(() => passkeyProblem())
const pk = reactive({ busy: false, error: null as string | null, renaming: null as string | null, name: '', confirming: null as string | null })
const day = (iso: string) => new Date(iso).toLocaleDateString(locale.value, { day: 'numeric', month: 'short', year: 'numeric' })
const keyNote = (p: Passkey) => `${p.rp_id} · ${p.last_used_at ? tr('ac.last_used', { date: day(p.last_used_at) }) : tr('ac.added_on', { date: day(p.created_at) })}`

async function addKey() {
  if (pk.busy) return
  pk.busy = true
  pk.error = null
  const why = await accounts.addPasskey(deviceName())
  pk.busy = false
  if (why === null) {
    markSeen('passkeys')
    toasts.push(tr('ac.pk_added', { button: tr('lg.passkey') }), 'success')
  } else if (why) pk.error = why
}

function startRename(p: Passkey) {
  Object.assign(pk, { renaming: p.id, name: p.name, confirming: null, error: null })
}

async function saveRename() {
  if (!pk.renaming) return
  pk.error = await accounts.renamePasskey(pk.renaming, pk.name.trim())
  if (!pk.error) pk.renaming = null
}

async function removeKey(p: Passkey) {
  pk.error = await accounts.removePasskey(p.id)
  pk.confirming = null
  if (!pk.error) toasts.push(tr('ac.pk_removed', { name: p.name }), 'success')
}

// ---- adding someone ----
const adding = ref(false)
const add = reactive({ name: '', username: '', password: '', again: '', admin: false, busy: false, error: null as string | null })

function openAdd() {
  Object.assign(add, { name: '', username: '', password: '', again: '', admin: false, busy: false, error: null })
  adding.value = true
}

async function submitAdd() {
  if (add.busy) return
  add.error = add.name.trim() ? passwordProblem(add.password, add.again) : tr('ac.e_name')
  if (add.error) return
  add.busy = true
  add.error = await accounts.add({ name: add.name.trim(), username: add.username, password: add.password, admin: add.admin })
  add.busy = false
  if (!add.error) {
    markSeen('accounts')
    adding.value = false
    toasts.push(tr('ac.added', { name: add.name.trim(), username: add.username.trim().toLowerCase() }), 'success')
  }
}

// ---- someone's account ----
const editing = ref<Account | null>(null)
const edit = reactive({
  name: '',
  admin: false,
  active: true,
  username: '',
  password: '',
  again: '',
  error: null as string | null,
  confirmRemove: false,
})
/** The owner is always an admin and always on; and nobody takes away their own access. */
const locked = computed(() => !!editing.value && (editing.value.is_owner || editing.value.id === accounts.me?.id))
/** The owner's username and password are theirs alone to set. */
const ownersSignIn = computed(() => !!editing.value?.is_owner && editing.value.id !== accounts.me?.id)

function openEdit(a: Account) {
  editing.value = a
  Object.assign(edit, { name: a.name, admin: isAdmin(a), active: a.is_active, username: a.username ?? '', password: '', again: '', error: null, confirmRemove: false })
}

const fresh = () => accounts.list.find((a) => a.id === editing.value?.id) ?? null

// Each part of the edit sheet saves on its own, under an `edit:` key of `work`.
async function saveDetails() {
  const a = editing.value
  if (!a) return
  edit.error = await accounts.update(a.id, {
    ...(edit.name.trim() !== a.name && { name: edit.name.trim() }),
    ...(!locked.value && edit.admin !== isAdmin(a) && { admin: edit.admin }),
    ...(!locked.value && edit.active !== a.is_active && { is_active: edit.active }),
  })
  if (!edit.error) {
    editing.value = fresh()
    toasts.push(tr('ac.saved', { name: edit.name.trim() }), 'success')
  }
}

async function savePassword() {
  const a = editing.value
  if (!a) return
  edit.error = passwordProblem(edit.password, edit.again)
  if (edit.error) return
  edit.error = await accounts.setPassword(a, edit.password, edit.username)
  if (!edit.error) {
    edit.password = edit.again = ''
    toasts.push(a.username ? tr('ac.new_pw', { name: a.name }) : tr('ac.can_sign_in', { name: a.name, username: edit.username.trim().toLowerCase() }), 'success')
    editing.value = fresh()
  }
}

async function saveUsername() {
  const a = editing.value
  if (!a || !a.username || edit.username.trim().toLowerCase() === a.username) return
  edit.error = await accounts.setUsername(a, edit.username)
  if (!edit.error) {
    toasts.push(tr('ac.signs_in', { name: a.name, username: edit.username.trim().toLowerCase() }), 'success')
    editing.value = fresh()
  }
}

async function remove() {
  const a = editing.value
  if (!a) return
  edit.error = await accounts.remove(a)
  if (!edit.error) {
    editing.value = null
    toasts.push(tr('ac.removed', { name: a.name }), 'success')
  }
}

const role = (a: Account) => tr(a.is_owner ? 'ac.owner' : isAdmin(a) ? 'ac.admin' : 'ac.member')

// ---- where people are (person.*) ----
const trackerName = (id: string) => {
  const n = hass.entities[id]?.attributes.friendly_name
  return typeof n === 'string' ? n : id
}
const accountName = (id: string | null) => (id ? (accounts.list.find((a) => a.id === id)?.name ?? tr('ac.gone')) : null)
/** Trackers to choose from: every device_tracker, plus any the person has that isn't around now. */
const trackerChoices = computed(() => {
  const ids = new Set(Object.keys(hass.entities).filter((id) => id.startsWith('device_tracker.')))
  for (const t of who.trackers) ids.add(t)
  return [...ids].sort((a, b) => trackerName(a).localeCompare(trackerName(b)))
})
/** Accounts a person can be tied to: ones no one else has. */
const freeAccounts = computed(() => people.value.filter((a) => !persons.list.some((p) => p.user_id === a.id && p.id !== who.id)))
const who = reactive({ open: false, id: '' as string, name: '', user: '' as string, trackers: [] as string[], busy: '' as '' | 'save' | 'remove', error: null as string | null, confirmRemove: false })

function openPerson(p?: Person) {
  Object.assign(who, { open: true, id: p?.id ?? '', name: p?.name ?? '', user: p?.user_id ?? '', trackers: [...(p?.device_trackers ?? [])], busy: '', error: null, confirmRemove: false })
}
async function savePerson() {
  if (who.busy) return
  who.busy = 'save'
  who.error = await persons.save({ name: who.name.trim(), user_id: who.user || null, device_trackers: who.trackers }, who.id || undefined)
  who.busy = ''
  if (!who.error) {
    markSeen('people')
    who.open = false
  }
}
async function removePerson() {
  const p = persons.list.find((x) => x.id === who.id)
  if (!p || who.busy) return
  if (!who.confirmRemove) return void (who.confirmRemove = true)
  who.busy = 'remove'
  who.error = await persons.remove(p)
  who.busy = ''
  if (!who.error) {
    who.open = false
    toasts.push(tr('ac.removed', { name: p.name }), 'success')
  }
}
</script>

<template>
  <div class="accounts">
    <p v-if="failed" class="error" role="alert">{{ failed }}</p>

    <section v-if="accounts.me" class="card" :aria-label="tr('ac.yours')">
      <h2><Icon name="key" :size="18" />{{ tr('ac.yours') }}</h2>
      <p class="who">
        <!-- One flex item, so the gap doesn't land before the comma of "…, signed in as". -->
        <span
          ><strong>{{ accounts.me.name }}</strong
          ><template v-if="mine?.username"
            ><template v-for="(part, i) in slotted(tr('ac.signed_in_as'))" :key="i"
              ><code v-if="part.slot">{{ mine.username }}</code><template v-else>{{ part.text }}</template></template
            ></template
          ></span
        >
        <span v-if="accounts.me.is_owner" class="pill">{{ tr('ac.owner') }}</span>
        <span v-else-if="accounts.me.is_admin" class="pill">{{ tr('ac.admin') }}</span>
        <span v-else class="pill">{{ tr('ac.member') }}</span>
      </p>

      <form v-if="accounts.me.hasPassword" class="form" data-testid="change-password" @submit.prevent="changeOwn">
        <h3>{{ tr('ac.change_title') }}</h3>
        <p class="hint">{{ tr('ac.change_hint') }}</p>
        <label class="field"><span>{{ tr('ac.current') }}</span><input v-model="own.current" class="input" type="password" autocomplete="current-password" required /></label>
        <label class="field"><span>{{ tr('ac.new') }}</span><input v-model="own.next" class="input" type="password" autocomplete="new-password" required /></label>
        <label class="field"><span>{{ tr('ac.new_again') }}</span><input v-model="own.again" class="input" type="password" autocomplete="new-password" required /></label>
        <div class="row"><button v-busy="own.busy" class="btn btn-primary" type="submit">{{ tr('ac.change') }}</button></div>
      </form>

      <form v-else-if="accounts.me.is_admin && mine" class="form" data-testid="give-myself" @submit.prevent="giveMyself">
        <h3>{{ tr('ac.give_title') }}</h3>
        <p class="hint">{{ tr('ac.give_hint') }}</p>
        <label class="field"><span>{{ tr('lg.username') }}</span><input v-model="own.username" class="input" autocomplete="username" autocapitalize="none" spellcheck="false" required /></label>
        <label class="field"><span>{{ tr('lg.password') }}</span><input v-model="own.next" class="input" type="password" autocomplete="new-password" required /></label>
        <label class="field"><span>{{ tr('ac.again') }}</span><input v-model="own.again" class="input" type="password" autocomplete="new-password" required /></label>
        <div class="row"><button v-busy="own.busy" class="btn btn-primary" type="submit">{{ tr('gen.save') }}</button></div>
      </form>
      <p v-else class="hint">{{ tr('ac.token_only') }}</p>

      <div v-if="firstRun" class="form" data-testid="first-run-token">
        <h3>{{ tr('ac.frt_title') }}<NewPip id="first-run-token" /></h3>
        <p class="hint">
          <template v-for="(part, i) in slotted(tr('ac.frt_hint'))" :key="i"
            ><code v-if="part.slot">initial_token</code><template v-else>{{ part.text }}</template></template
          >
        </p>
        <div v-if="!firstRunConfirm" class="row">
          <button class="btn btn-ghost danger" type="button" data-testid="revoke-first-run" @click="firstRunConfirm = true">{{ tr('ac.frt_revoke') }}</button>
        </div>
        <div v-else class="row">
          <button class="btn btn-ghost" type="button" @click="firstRunConfirm = false">{{ tr('ac.keep_it') }}</button>
          <button v-busy="work.is('first-run')" class="btn btn-danger" type="button" data-testid="revoke-first-run-confirm" @click="work.run('first-run', revokeFirstRun)">{{ tr('tv.revoke') }}</button>
        </div>
      </div>

      <p v-if="own.error" class="error" role="alert">{{ own.error }}</p>
      <p v-else-if="own.done" class="done" role="status">{{ own.done }}</p>
      <p v-if="own.changed && !own.error" class="hint" data-testid="tokens-stay">
        <template v-for="(part, i) in slotted(tr('ac.tokens_stay'))" :key="i"
          ><RouterLink v-if="part.slot" to="/settings/tokens">{{ tr('tv.title') }}</RouterLink><template v-else>{{ part.text }}</template></template
        >
      </p>

      <div v-if="accounts.passkeysOn" class="form" data-testid="passkeys">
        <h3>{{ tr('ac.passkeys') }}<NewPip id="passkeys" /></h3>
        <p class="hint">{{ tr('ac.pk_hint') }}</p>
        <p class="hint">
          <template v-for="(part, i) in slotted(tr('ac.pk_use'))" :key="i"
            ><strong v-if="part.slot">{{ tr('lg.username') }}</strong><template v-else>{{ part.text }}</template></template
          ><NewPip id="passkey-autofill" />
        </p>
        <ul v-if="accounts.passkeys.length" class="keys">
          <li v-for="p in accounts.passkeys" :key="p.id" :data-passkey="p.id">
            <form v-if="pk.renaming === p.id" class="rename" data-testid="rename-passkey" @submit.prevent="work.run('rename-passkey', saveRename)">
              <input v-model="pk.name" class="input" maxlength="64" :aria-label="tr('ac.pk_name')" required />
              <button v-busy="work.is('rename-passkey')" class="btn btn-small" type="submit">{{ tr('gen.save') }}</button>
              <button class="btn btn-ghost btn-small" type="button" @click="pk.renaming = null">{{ tr('gen.cancel') }}</button>
            </form>
            <template v-else-if="pk.confirming === p.id">
              <span class="name">{{ tr('ac.pk_confirm', { name: p.name }) }}</span>
              <button class="btn btn-ghost btn-small" type="button" @click="pk.confirming = null">{{ tr('ss.keep') }}</button>
              <button v-busy="work.is(`remove-passkey:${p.id}`)" class="btn btn-danger btn-small" type="button" data-testid="remove-passkey-confirm" @click="work.run(`remove-passkey:${p.id}`, () => removeKey(p))">{{ tr('ap.remove') }}</button>
            </template>
            <template v-else>
              <Icon name="key" :size="18" />
              <span class="name"><strong>{{ p.name }}</strong><small>{{ keyNote(p) }}</small></span>
              <button class="btn btn-ghost btn-small" type="button" :aria-label="tr('ac.rename_x', { name: p.name })" @click="startRename(p)"><Icon name="edit" :size="16" />{{ tr('ac.rename') }}</button>
              <button class="btn btn-ghost btn-small danger" type="button" :aria-label="tr('vo.remove_x', { name: p.name })" @click="pk.confirming = p.id"><Icon name="trash" :size="16" />{{ tr('ap.remove') }}</button>
            </template>
          </li>
        </ul>
        <p v-if="passkeyWhyNot" class="hint" data-testid="passkey-why-not">
          {{ passkeyWhyNot }}
          <a v-if="passkeyWhyNot !== tr('ac.pk_unsupported')" :href="REMOTE_ACCESS_DOCS" target="_blank" rel="noopener">{{ tr('ac.https_link') }}</a>
        </p>
        <div v-else class="row">
          <button v-busy="pk.busy" class="btn" type="button" data-testid="add-passkey" @click="addKey">
            <Icon name="plus" :size="16" />{{ tr('ac.pk_add') }}
          </button>
        </div>
        <p v-if="pk.error" class="error" role="alert">{{ pk.error }}</p>
      </div>
    </section>

    <section v-if="accounts.canManage" class="card" :aria-label="tr('ac.people')">
      <div class="head">
        <div class="head-copy">
          <h2><Icon name="people" :size="18" />{{ tr('ac.people') }}<NewPip id="accounts" /></h2>
          <p class="hint">{{ tr('ac.roles_hint') }}</p>
        </div>
        <button class="btn" type="button" data-testid="add-person" @click="openAdd"><Icon name="plus" :size="16" />{{ tr('ac.add_account') }}</button>
      </div>
      <ul class="people">
        <li v-for="a in people" :key="a.id" :data-account="a.id" :class="{ off: !a.is_active }">
          <span class="avatar" aria-hidden="true">{{ a.name.slice(0, 1).toUpperCase() }}</span>
          <span class="name">
            <strong>{{ a.name }}</strong>
            <small>{{ a.username ?? tr('ac.no_pw') }}</small>
          </span>
          <span class="pill" :class="{ 'pill-on': isAdmin(a) }">{{ role(a) }}</span>
          <span v-if="!a.is_active" class="pill pill-warn">{{ tr('ac.off') }}</span>
          <button class="btn btn-ghost btn-small" type="button" :aria-label="tr('cc.edit_x', { name: a.name })" @click="openEdit(a)"><Icon name="edit" :size="16" />{{ tr('db.edit') }}</button>
        </li>
      </ul>
    </section>

    <section v-if="accounts.canManage && persons.supported" class="card" :aria-label="tr('ac.whos_home')" data-testid="persons">
      <div class="head">
        <div class="head-copy">
          <h2><Icon name="home" :size="18" />{{ tr('ac.whos_home') }}<NewPip id="people" /></h2>
          <p class="hint">{{ tr('ac.presence_summary') }}</p>
        </div>
        <button class="btn" type="button" data-testid="add-someone" @click="openPerson()"><Icon name="plus" :size="16" />{{ tr('ac.add_person') }}</button>
      </div>
      <details class="presence-help">
        <summary>{{ tr('ac.how') }}</summary>
        <p class="hint">
          <template v-for="(part, i) in slotted(tr('ac.persons_hint'))" :key="i"
            ><code v-if="part.slot">zone.home</code><template v-else>{{ part.text }}</template></template
          >{{ ' ' }}
          <a :href="PEOPLE_DOCS" target="_blank" rel="noopener">{{ tr('ac.presence_guide') }}</a>
        </p>
        <p class="hint" data-testid="map-hint">
          <template v-for="(part, i) in slotted(tr('ac.map_hint'))" :key="i"
            ><strong v-if="part.slot">{{ tr('ct.map') }}</strong><template v-else>{{ part.text }}</template></template
          ><NewPip id="map-card" />
        </p>
      </details>
      <ul class="people" data-testid="person-list">
        <li v-for="p in persons.list" :key="p.id" :data-person="p.id">
          <span class="avatar" aria-hidden="true">{{ p.name.slice(0, 1).toUpperCase() }}</span>
          <span class="name">
            <strong>{{ p.name }}</strong>
            <small>{{ p.device_trackers.length ? p.device_trackers.map(trackerName).join(', ') : tr('ac.no_trackers') }}{{ accountName(p.user_id) ? ` · ${accountName(p.user_id)}` : '' }}</small>
          </span>
          <span v-if="persons.whereIs(p)" class="pill" :class="{ 'pill-on': persons.isHome(p) }">{{ persons.whereIs(p) }}</span>
          <button class="btn btn-ghost btn-small" type="button" :aria-label="tr('ac.edit_trackers', { name: p.name })" @click="openPerson(p)"><Icon name="edit" :size="16" />{{ tr('db.edit') }}</button>
        </li>
      </ul>
    </section>

    <Sheet :open="who.open" labelledby="person-title" @close="who.open = false">
      <form class="sheet-form" data-testid="person-form" @submit.prevent="savePerson">
        <header class="top">
          <h2 id="person-title">{{ who.id ? who.name || tr('ac.person') : tr('ac.add_person') }}</h2>
          <button class="icon-btn" type="button" :aria-label="tr('dr.close')" @click="who.open = false"><Icon name="close" /></button>
        </header>
        <label class="field"><span>{{ tr('nd.name') }}</span><input v-model="who.name" class="input" data-autofocus required maxlength="64" /></label>
        <label class="field">
          <span>{{ tr('ac.account') }}</span>
          <select v-model="who.user" class="input" data-testid="person-account">
            <option value="">{{ tr('ac.none') }}</option>
            <option v-for="a in freeAccounts" :key="a.id" :value="a.id">{{ a.name }}</option>
          </select>
        </label>
        <fieldset class="roles">
          <legend>{{ tr('ac.trackers') }}</legend>
          <p v-if="!trackerChoices.length" class="hint">
            <template v-for="(part, i) in slotted(tr('ac.no_trackers_hint'))" :key="i"
              ><a v-if="part.slot" :href="MOBILE_APP_DOCS" target="_blank" rel="noopener">{{ tr('ac.add_phone') }}</a><template v-else>{{ part.text }}</template></template
            >
          </p>
          <label v-for="t in trackerChoices" :key="t" class="check"><input v-model="who.trackers" type="checkbox" :value="t" /> {{ trackerName(t) }}</label>
        </fieldset>
        <p v-if="who.error" class="error" role="alert">{{ who.error }}</p>
        <div class="row">
          <button v-if="who.id" v-busy="who.busy === 'remove'" class="btn btn-ghost danger" type="button" data-testid="remove-person" @click="removePerson">
            {{ who.confirmRemove ? tr('ac.remove_q', { name: who.name }) : tr('ap.remove') }}
          </button>
          <button class="btn btn-ghost" type="button" @click="who.open = false">{{ tr('gen.cancel') }}</button>
          <button v-busy="who.busy === 'save'" class="btn btn-primary" type="submit">{{ tr('gen.save') }}</button>
        </div>
      </form>
    </Sheet>

    <Sheet :open="adding" labelledby="add-title" @close="adding = false">
      <form class="sheet-form" data-testid="add-form" @submit.prevent="submitAdd">
        <header class="top">
          <h2 id="add-title">{{ tr('ac.add_person') }}</h2>
          <button class="icon-btn" type="button" :aria-label="tr('dr.close')" @click="adding = false"><Icon name="close" /></button>
        </header>
        <label class="field"><span>{{ tr('nd.name') }}</span><input v-model="add.name" class="input" data-autofocus required maxlength="64" /></label>
        <label class="field"><span>{{ tr('lg.username') }}</span><input v-model="add.username" class="input" autocomplete="off" autocapitalize="none" spellcheck="false" required /></label>
        <label class="field"><span>{{ tr('lg.password') }}</span><input v-model="add.password" class="input" type="password" autocomplete="new-password" required /></label>
        <label class="field"><span>{{ tr('ac.again') }}</span><input v-model="add.again" class="input" type="password" autocomplete="new-password" required /></label>
        <label class="check"><input v-model="add.admin" type="checkbox" /> {{ tr('ac.admin_check') }}</label>
        <p v-if="add.error" class="error" role="alert">{{ add.error }}</p>
        <div class="row">
          <button class="btn btn-ghost" type="button" @click="adding = false">{{ tr('gen.cancel') }}</button>
          <button v-busy="add.busy" class="btn btn-primary" type="submit">{{ tr('ed.add') }}</button>
        </div>
      </form>
    </Sheet>

    <Sheet :open="!!editing" labelledby="edit-title" @close="editing = null">
      <div v-if="editing" class="sheet-form" data-testid="edit-sheet">
        <header class="top">
          <h2 id="edit-title">{{ editing.name }}</h2>
          <button class="icon-btn" type="button" :aria-label="tr('dr.close')" @click="editing = null"><Icon name="close" /></button>
        </header>

        <form class="part" data-testid="edit-details" @submit.prevent="work.run('edit:details', saveDetails)">
          <label class="field"><span>{{ tr('nd.name') }}</span><input v-model="edit.name" class="input" required maxlength="64" /></label>
          <fieldset class="roles" :disabled="locked">
            <legend>{{ tr('ac.role') }}</legend>
            <label><input v-model="edit.admin" type="radio" :value="true" name="role" /> {{ tr('ac.admin') }}</label>
            <label><input v-model="edit.admin" type="radio" :value="false" name="role" /> {{ tr('ac.member') }}</label>
          </fieldset>
          <label class="check"><input v-model="edit.active" type="checkbox" :disabled="locked" data-testid="active" /> {{ tr('ac.can_sign') }}</label>
          <p v-if="locked" class="hint">{{ editing.is_owner ? tr('ac.owner_locked') : tr('ac.self_locked') }}</p>
          <div class="row"><button v-busy="work.is('edit:details')" class="btn btn-primary" type="submit">{{ tr('gen.save') }}</button></div>
        </form>

        <p v-if="ownersSignIn" class="part hint" data-testid="owners-sign-in">{{ tr('ac.owners_signin') }}</p>
        <form v-else class="part" data-testid="edit-password" @submit.prevent="work.run('edit:password', savePassword)">
          <h3>{{ editing.username ? tr('ac.set_new') : tr('ac.give_them') }}</h3>
          <p v-if="editing.username" class="hint">{{ tr('ac.signed_out') }}</p>
          <label v-if="!editing.username" class="field"><span>{{ tr('lg.username') }}</span><input v-model="edit.username" class="input" autocomplete="off" autocapitalize="none" spellcheck="false" required /></label>
          <label class="field"><span>{{ tr('lg.password') }}</span><input v-model="edit.password" class="input" type="password" autocomplete="new-password" required /></label>
          <label class="field"><span>{{ tr('ac.again') }}</span><input v-model="edit.again" class="input" type="password" autocomplete="new-password" required /></label>
          <div class="row"><button v-busy="work.is('edit:password')" class="btn" type="submit">{{ editing.username ? tr('ac.set_pw') : tr('gen.save') }}</button></div>
        </form>

        <form v-if="editing.username && !ownersSignIn" class="part" data-testid="edit-username" @submit.prevent="work.run('edit:username', saveUsername)">
          <label class="field"><span>{{ tr('lg.username') }}</span><input v-model="edit.username" class="input" autocomplete="off" autocapitalize="none" spellcheck="false" required /></label>
          <div class="row"><button v-busy="work.is('edit:username')" class="btn" type="submit" :disabled="!work.is('edit:username') && edit.username.trim().toLowerCase() === editing.username">{{ tr('ac.change_username') }}</button></div>
        </form>

        <p v-if="edit.error" class="error" role="alert">{{ edit.error }}</p>

        <div v-if="!locked" class="part remove">
          <template v-if="!edit.confirmRemove">
            <button class="btn btn-ghost danger" type="button" data-testid="remove" @click="edit.confirmRemove = true"><Icon name="trash" :size="16" />{{ tr('vo.remove_x', { name: editing.name }) }}</button>
          </template>
          <template v-else>
            <p>{{ tr('ac.confirm_remove', { name: editing.name }) }}</p>
            <div class="row">
              <button class="btn btn-ghost" type="button" @click="edit.confirmRemove = false">{{ tr('ss.keep') }}</button>
              <button v-busy="work.is('edit:remove')" class="btn btn-danger" type="button" data-testid="remove-confirm" @click="work.run('edit:remove', remove)">{{ tr('ap.remove') }}</button>
            </div>
          </template>
        </div>
      </div>
    </Sheet>
  </div>
</template>

<style scoped>
.accounts {
  display: grid;
  gap: 32px;
  min-width: 0;
}
h2 {
  display: flex;
  align-items: center;
  gap: 8px;
}
h3 {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  font-size: var(--t-m);
}
.head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
.head-copy {
  display: grid;
  gap: 8px;
  flex: 1 1 22rem;
  min-width: 0;
  max-width: 65ch;
}
.head > .btn { flex: none; max-width: 100%; white-space: normal; }
.presence-help { margin-top: 12px; max-width: 65ch; }
.presence-help summary { width: fit-content; cursor: pointer; color: var(--ink-muted); font-size: var(--t-s); }
.presence-help[open] summary { margin-bottom: 8px; }
.presence-help .hint + .hint { margin-top: 8px; }
.head .btn,
.people .btn,
.keys .btn,
[data-testid='add-passkey'],
.remove .btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.who {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.form,
.part {
  display: grid;
  gap: 12px;
  max-width: 420px;
}
.form {
  margin-top: 12px;
}
.row {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
  margin: 0;
}
.error {
  color: var(--danger);
}
.done {
  color: var(--ink-muted);
}
.people {
  list-style: none;
  margin: 12px 0 0;
  padding: 0;
  display: grid;
}
.people li {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 0;
  border-top: 1px solid var(--line);
}
.keys {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.keys li {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 0;
  border-top: 1px solid var(--line);
}
.keys li:last-child {
  border-bottom: 1px solid var(--line);
}
.rename {
  display: flex;
  gap: 8px;
  flex: 1;
}
.rename .input {
  flex: 1;
  min-width: 0;
}
.people li.off .name {
  opacity: 0.6;
}
.avatar {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  flex: none;
  border-radius: var(--radius-dot);
  background: var(--accent-soft);
  color: var(--accent);
  font-weight: 800;
}
.name {
  display: grid;
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.name small {
  color: var(--ink-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.sheet-form {
  display: grid;
  gap: 16px;
  padding: 20px;
}
.sheet-form .top {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.sheet-form .top h2 {
  margin: 0;
}
.sheet-form .part + .part {
  padding-top: 16px;
  border-top: 1px solid var(--line);
}
.roles {
  display: flex;
  gap: 16px;
  border: 0;
  padding: 0;
  margin: 0;
}
.roles legend {
  font-size: var(--t-s);
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  margin-bottom: 6px;
}
.check {
  display: flex;
  align-items: center;
  gap: 8px;
}
.danger {
  color: var(--danger);
}
</style>
