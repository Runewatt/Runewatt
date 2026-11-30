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
  if ([...p].length < MIN_PASSWORD) return `A password needs at least ${MIN_PASSWORD} characters.`
  if (p !== again) return 'The two passwords aren’t the same.'
  return null
}

// ---- your account ----
const own = reactive({ username: '', current: '', next: '', again: '', busy: false, error: null as string | null, done: null as string | null, changed: false })

async function changeOwn() {
  own.error = passwordProblem(own.next, own.again)
  own.done = null
  own.changed = false
  if (own.error) return
  own.busy = true
  own.error = await accounts.changeOwnPassword(own.current, own.next)
  own.busy = false
  if (!own.error) {
    own.current = own.next = own.again = ''
    own.done = 'Changed. You’re signed out everywhere else.'
    own.changed = true
  }
}

/** The owner starts with only the access token printed on first start: give yourself a username and password. */
async function giveMyself() {
  const me = mine.value
  if (!me) return
  own.error = passwordProblem(own.next, own.again)
  own.done = null
  if (own.error) return
  own.busy = true
  own.error = await accounts.setPassword(me, own.next, own.username)
  own.busy = false
  if (!own.error) {
    markSeen('accounts')
    own.next = own.again = ''
    own.done = `Done. Sign in as ${own.username.trim().toLowerCase()} from now on.`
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
async function revokeFirstRun() {
  const t = firstRun.value
  if (t && (await tokens.revoke(t.id))) firstRunConfirm.value = false
}

// ---- your passkeys ----
/** Why this page can't make a passkey, if it can't. */
const passkeyWhyNot = passkeyProblem()
const pk = reactive({ busy: false, error: null as string | null, renaming: null as string | null, name: '', confirming: null as string | null })
const day = (iso: string) => new Date(iso).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' })
const keyNote = (p: Passkey) => `${p.rp_id} · ${p.last_used_at ? `last used ${day(p.last_used_at)}` : `added ${day(p.created_at)}`}`

async function addKey() {
  pk.busy = true
  pk.error = null
  const why = await accounts.addPasskey(deviceName())
  pk.busy = false
  if (why === null) {
    markSeen('passkeys')
    toasts.push('Passkey added. Use it on the sign-in page with “Sign in with a passkey”.', 'success')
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
  if (!pk.error) toasts.push(`Removed the passkey ${p.name}.`, 'success')
}

// ---- adding someone ----
const adding = ref(false)
const add = reactive({ name: '', username: '', password: '', again: '', admin: false, busy: false, error: null as string | null })

function openAdd() {
  Object.assign(add, { name: '', username: '', password: '', again: '', admin: false, busy: false, error: null })
  adding.value = true
}

async function submitAdd() {
  add.error = add.name.trim() ? passwordProblem(add.password, add.again) : 'Give them a name.'
  if (add.error) return
  add.busy = true
  add.error = await accounts.add({ name: add.name.trim(), username: add.username, password: add.password, admin: add.admin })
  add.busy = false
  if (!add.error) {
    markSeen('accounts')
    adding.value = false
    toasts.push(`Added ${add.name.trim()}. They sign in as ${add.username.trim().toLowerCase()}.`, 'success')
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
  busy: false,
  error: null as string | null,
  confirmRemove: false,
})
/** The owner is always an admin and always on; and nobody takes away their own access. */
const locked = computed(() => !!editing.value && (editing.value.is_owner || editing.value.id === accounts.me?.id))
/** The owner's username and password are theirs alone to set. */
const ownersSignIn = computed(() => !!editing.value?.is_owner && editing.value.id !== accounts.me?.id)

function openEdit(a: Account) {
  editing.value = a
  Object.assign(edit, { name: a.name, admin: isAdmin(a), active: a.is_active, username: a.username ?? '', password: '', again: '', busy: false, error: null, confirmRemove: false })
}

const fresh = () => accounts.list.find((a) => a.id === editing.value?.id) ?? null

async function saveDetails() {
  const a = editing.value
  if (!a) return
  edit.busy = true
  edit.error = await accounts.update(a.id, {
    ...(edit.name.trim() !== a.name && { name: edit.name.trim() }),
    ...(!locked.value && edit.admin !== isAdmin(a) && { admin: edit.admin }),
    ...(!locked.value && edit.active !== a.is_active && { is_active: edit.active }),
  })
  edit.busy = false
  if (!edit.error) {
    editing.value = fresh()
    toasts.push(`Saved ${edit.name.trim()}.`, 'success')
  }
}

async function savePassword() {
  const a = editing.value
  if (!a) return
  edit.error = passwordProblem(edit.password, edit.again)
  if (edit.error) return
  edit.busy = true
  edit.error = await accounts.setPassword(a, edit.password, edit.username)
  edit.busy = false
  if (!edit.error) {
    edit.password = edit.again = ''
    toasts.push(a.username ? `New password set. ${a.name} is signed out everywhere.` : `${a.name} can sign in as ${edit.username.trim().toLowerCase()} now.`, 'success')
    editing.value = fresh()
  }
}

async function saveUsername() {
  const a = editing.value
  if (!a || !a.username || edit.username.trim().toLowerCase() === a.username) return
  edit.busy = true
  edit.error = await accounts.setUsername(a, edit.username)
  edit.busy = false
  if (!edit.error) {
    toasts.push(`${a.name} signs in as ${edit.username.trim().toLowerCase()} now.`, 'success')
    editing.value = fresh()
  }
}

async function remove() {
  const a = editing.value
  if (!a) return
  edit.busy = true
  edit.error = await accounts.remove(a)
  edit.busy = false
  if (!edit.error) {
    editing.value = null
    toasts.push(`Removed ${a.name}.`, 'success')
  }
}

const role = (a: Account) => (a.is_owner ? 'Owner' : isAdmin(a) ? 'Admin' : 'Member')

// ---- where people are (person.*) ----
const trackerName = (id: string) => {
  const n = hass.entities[id]?.attributes.friendly_name
  return typeof n === 'string' ? n : id
}
const accountName = (id: string | null) => (id ? (accounts.list.find((a) => a.id === id)?.name ?? 'an account that’s gone') : null)
/** Trackers to choose from: every device_tracker, plus any the person has that isn't around now. */
const trackerChoices = computed(() => {
  const ids = new Set(Object.keys(hass.entities).filter((id) => id.startsWith('device_tracker.')))
  for (const t of who.trackers) ids.add(t)
  return [...ids].sort((a, b) => trackerName(a).localeCompare(trackerName(b)))
})
/** Accounts a person can be tied to: ones no one else has. */
const freeAccounts = computed(() => people.value.filter((a) => !persons.list.some((p) => p.user_id === a.id && p.id !== who.id)))
const who = reactive({ open: false, id: '' as string, name: '', user: '' as string, trackers: [] as string[], busy: false, error: null as string | null, confirmRemove: false })

function openPerson(p?: Person) {
  Object.assign(who, { open: true, id: p?.id ?? '', name: p?.name ?? '', user: p?.user_id ?? '', trackers: [...(p?.device_trackers ?? [])], busy: false, error: null, confirmRemove: false })
}
async function savePerson() {
  who.busy = true
  who.error = await persons.save({ name: who.name.trim(), user_id: who.user || null, device_trackers: who.trackers }, who.id || undefined)
  who.busy = false
  if (!who.error) {
    markSeen('people')
    who.open = false
  }
}
async function removePerson() {
  const p = persons.list.find((x) => x.id === who.id)
  if (!p) return
  if (!who.confirmRemove) return void (who.confirmRemove = true)
  who.busy = true
  who.error = await persons.remove(p)
  who.busy = false
  if (!who.error) {
    who.open = false
    toasts.push(`Removed ${p.name}.`, 'success')
  }
}
</script>

<template>
  <div class="accounts">
    <p v-if="failed" class="error" role="alert">{{ failed }}</p>

    <section v-if="accounts.me" class="card" aria-label="Your account">
      <h2><Icon name="key" :size="18" />Your account</h2>
      <p class="who">
        <strong>{{ accounts.me.name }}</strong>
        <template v-if="mine?.username">, signed in as <code>{{ mine.username }}</code></template>
        <span v-if="accounts.me.is_owner" class="pill">Owner</span>
        <span v-else-if="accounts.me.is_admin" class="pill">Admin</span>
        <span v-else class="pill">Member</span>
      </p>

      <form v-if="accounts.me.hasPassword" class="form" data-testid="change-password" @submit.prevent="changeOwn">
        <h3>Change your password</h3>
        <p class="hint">You stay signed in here; every other device has to sign in again.</p>
        <label class="field"><span>Current password</span><input v-model="own.current" class="input" type="password" autocomplete="current-password" required /></label>
        <label class="field"><span>New password</span><input v-model="own.next" class="input" type="password" autocomplete="new-password" required /></label>
        <label class="field"><span>New password again</span><input v-model="own.again" class="input" type="password" autocomplete="new-password" required /></label>
        <div class="row"><button class="btn btn-primary" type="submit" :disabled="own.busy">{{ own.busy ? 'Changing…' : 'Change password' }}</button></div>
      </form>

      <form v-else-if="accounts.me.is_admin && mine" class="form" data-testid="give-myself" @submit.prevent="giveMyself">
        <h3>Give yourself a password</h3>
        <p class="hint">
          You signed in with an access token. With a username and password, you sign in from any browser without one, and
          the token printed on first start can be put away.
        </p>
        <label class="field"><span>Username</span><input v-model="own.username" class="input" autocomplete="username" autocapitalize="none" spellcheck="false" required /></label>
        <label class="field"><span>Password</span><input v-model="own.next" class="input" type="password" autocomplete="new-password" required /></label>
        <label class="field"><span>Password again</span><input v-model="own.again" class="input" type="password" autocomplete="new-password" required /></label>
        <div class="row"><button class="btn btn-primary" type="submit" :disabled="own.busy">{{ own.busy ? 'Saving…' : 'Save' }}</button></div>
      </form>
      <p v-else class="hint">You signed in with an access token. An admin can give you a username and password here.</p>

      <div v-if="firstRun" class="form" data-testid="first-run-token">
        <h3>The first-run token<NewPip id="first-run-token" /></h3>
        <p class="hint">
          The access token printed on first start still works, and never expires. Now that you sign in without it, revoke
          it: Runewatt deletes its <code>initial_token</code> file too. Anything still using it, like a script, stops working.
        </p>
        <div v-if="!firstRunConfirm" class="row">
          <button class="btn btn-ghost danger" type="button" data-testid="revoke-first-run" @click="firstRunConfirm = true">Revoke the first-run token</button>
        </div>
        <div v-else class="row">
          <button class="btn btn-ghost" type="button" @click="firstRunConfirm = false">Keep it</button>
          <button class="btn btn-danger" type="button" data-testid="revoke-first-run-confirm" @click="revokeFirstRun">Revoke</button>
        </div>
      </div>

      <p v-if="own.error" class="error" role="alert">{{ own.error }}</p>
      <p v-else-if="own.done" class="done" role="status">{{ own.done }}</p>
      <p v-if="own.changed && !own.error" class="hint" data-testid="tokens-stay">
        Tokens you made keep working, as a wall tablet’s should. If someone else may have used your account, look through
        <RouterLink to="/settings/tokens">Access tokens</RouterLink> for any you don’t know.
      </p>

      <div v-if="accounts.passkeysOn" class="form" data-testid="passkeys">
        <h3>Passkeys<NewPip id="passkeys" /></h3>
        <p class="hint">
          Sign in with your device’s fingerprint, face or PIN instead of a password. A passkey works only at the address it
          was made at, so nobody can trick you into using it anywhere else.
        </p>
        <p class="hint">
          To use one, tap <strong>Username</strong> on the sign-in page and choose it from the browser’s list.<NewPip id="passkey-autofill" />
        </p>
        <ul v-if="accounts.passkeys.length" class="keys">
          <li v-for="p in accounts.passkeys" :key="p.id" :data-passkey="p.id">
            <form v-if="pk.renaming === p.id" class="rename" data-testid="rename-passkey" @submit.prevent="saveRename">
              <input v-model="pk.name" class="input" maxlength="64" required aria-label="Passkey name" />
              <button class="btn btn-small" type="submit">Save</button>
              <button class="btn btn-ghost btn-small" type="button" @click="pk.renaming = null">Cancel</button>
            </form>
            <template v-else-if="pk.confirming === p.id">
              <span class="name">Remove {{ p.name }}? It stops signing you in at once.</span>
              <button class="btn btn-ghost btn-small" type="button" @click="pk.confirming = null">Keep</button>
              <button class="btn btn-danger btn-small" type="button" data-testid="remove-passkey-confirm" @click="removeKey(p)">Remove</button>
            </template>
            <template v-else>
              <Icon name="key" :size="18" />
              <span class="name"><strong>{{ p.name }}</strong><small>{{ keyNote(p) }}</small></span>
              <button class="btn btn-ghost btn-small" type="button" :aria-label="`Rename ${p.name}`" @click="startRename(p)"><Icon name="edit" :size="16" />Rename</button>
              <button class="btn btn-ghost btn-small danger" type="button" :aria-label="`Remove ${p.name}`" @click="pk.confirming = p.id"><Icon name="trash" :size="16" />Remove</button>
            </template>
          </li>
        </ul>
        <p v-if="passkeyWhyNot" class="hint" data-testid="passkey-why-not">
          {{ passkeyWhyNot }}
          <a v-if="!passkeyWhyNot.includes('support')" :href="REMOTE_ACCESS_DOCS" target="_blank" rel="noopener">Getting an https address</a>
        </p>
        <div v-else class="row">
          <button class="btn" type="button" data-testid="add-passkey" :disabled="pk.busy" @click="addKey">
            <Icon name="plus" :size="16" />{{ pk.busy ? 'Waiting for your device…' : 'Add a passkey' }}
          </button>
        </div>
        <p v-if="pk.error" class="error" role="alert">{{ pk.error }}</p>
      </div>
    </section>

    <section v-if="accounts.canManage" class="card" aria-label="People">
      <div class="head">
        <h2><Icon name="people" :size="18" />People<NewPip id="accounts" /></h2>
        <button class="btn" type="button" data-testid="add-person" @click="openAdd"><Icon name="plus" :size="16" />Add a person</button>
      </div>
      <p class="hint">Admins change how the home is set up. Members see and control it, and make tokens of their own.</p>
      <ul class="people">
        <li v-for="a in people" :key="a.id" :data-account="a.id" :class="{ off: !a.is_active }">
          <span class="avatar" aria-hidden="true">{{ a.name.slice(0, 1).toUpperCase() }}</span>
          <span class="name">
            <strong>{{ a.name }}</strong>
            <small>{{ a.username ?? 'No password yet' }}</small>
          </span>
          <span class="pill" :class="{ 'pill-on': isAdmin(a) }">{{ role(a) }}</span>
          <span v-if="!a.is_active" class="pill pill-warn">Turned off</span>
          <button class="btn btn-ghost btn-small" type="button" :aria-label="`Edit ${a.name}`" @click="openEdit(a)"><Icon name="edit" :size="16" />Edit</button>
        </li>
      </ul>
    </section>

    <section v-if="accounts.canManage && persons.supported" class="card" aria-label="Who’s home" data-testid="persons">
      <div class="head">
        <h2><Icon name="home" :size="18" />Who’s home<NewPip id="people" /></h2>
        <button class="btn btn-ghost" type="button" data-testid="add-someone" @click="openPerson()"><Icon name="plus" :size="16" />Someone without an account</button>
      </div>
      <p class="hint">
        Each person is home, in a zone or away, going by their trackers: their phone with Home Assistant’s app, or a router or presence plugin.
        <code>zone.home</code> counts who’s home, for automations. <a :href="PEOPLE_DOCS" target="_blank" rel="noopener">How it works</a>
      </p>
      <p class="hint" data-testid="map-hint">
        A dashboard’s <strong>Map</strong> card shows where everyone is, around your zones, drawn without map tiles.<NewPip id="map-card" />
      </p>
      <ul class="people" data-testid="person-list">
        <li v-for="p in persons.list" :key="p.id" :data-person="p.id">
          <span class="avatar" aria-hidden="true">{{ p.name.slice(0, 1).toUpperCase() }}</span>
          <span class="name">
            <strong>{{ p.name }}</strong>
            <small>{{ p.device_trackers.length ? p.device_trackers.map(trackerName).join(', ') : 'No trackers' }}{{ accountName(p.user_id) ? ` · ${accountName(p.user_id)}` : '' }}</small>
          </span>
          <span v-if="persons.whereIs(p)" class="pill" :class="{ 'pill-on': persons.whereIs(p) === 'Home' }">{{ persons.whereIs(p) }}</span>
          <button class="btn btn-ghost btn-small" type="button" :aria-label="`Edit ${p.name}’s trackers`" @click="openPerson(p)"><Icon name="edit" :size="16" />Edit</button>
        </li>
      </ul>
    </section>

    <Sheet :open="who.open" labelledby="person-title" @close="who.open = false">
      <form class="sheet-form" data-testid="person-form" @submit.prevent="savePerson">
        <header class="top">
          <h2 id="person-title">{{ who.id ? who.name || 'Person' : 'Someone without an account' }}</h2>
          <button class="icon-btn" type="button" aria-label="Close" @click="who.open = false"><Icon name="close" /></button>
        </header>
        <label class="field"><span>Name</span><input v-model="who.name" class="input" data-autofocus required maxlength="64" /></label>
        <label class="field">
          <span>Account</span>
          <select v-model="who.user" class="input" data-testid="person-account">
            <option value="">None</option>
            <option v-for="a in freeAccounts" :key="a.id" :value="a.id">{{ a.name }}</option>
          </select>
        </label>
        <fieldset class="roles">
          <legend>Trackers</legend>
          <p v-if="!trackerChoices.length" class="hint">
            No trackers yet. <a :href="MOBILE_APP_DOCS" target="_blank" rel="noopener">Add a phone with Home Assistant’s app</a>, or a presence plugin.
          </p>
          <label v-for="t in trackerChoices" :key="t" class="check"><input v-model="who.trackers" type="checkbox" :value="t" /> {{ trackerName(t) }}</label>
        </fieldset>
        <p v-if="who.error" class="error" role="alert">{{ who.error }}</p>
        <div class="row">
          <button v-if="who.id" class="btn btn-ghost danger" type="button" :disabled="who.busy" data-testid="remove-person" @click="removePerson">
            {{ who.confirmRemove ? `Remove ${who.name}?` : 'Remove' }}
          </button>
          <button class="btn btn-ghost" type="button" @click="who.open = false">Cancel</button>
          <button class="btn btn-primary" type="submit" :disabled="who.busy">{{ who.busy ? 'Saving…' : 'Save' }}</button>
        </div>
      </form>
    </Sheet>

    <Sheet :open="adding" labelledby="add-title" @close="adding = false">
      <form class="sheet-form" data-testid="add-form" @submit.prevent="submitAdd">
        <header class="top">
          <h2 id="add-title">Add a person</h2>
          <button class="icon-btn" type="button" aria-label="Close" @click="adding = false"><Icon name="close" /></button>
        </header>
        <label class="field"><span>Name</span><input v-model="add.name" class="input" data-autofocus required maxlength="64" /></label>
        <label class="field"><span>Username</span><input v-model="add.username" class="input" autocomplete="off" autocapitalize="none" spellcheck="false" required /></label>
        <label class="field"><span>Password</span><input v-model="add.password" class="input" type="password" autocomplete="new-password" required /></label>
        <label class="field"><span>Password again</span><input v-model="add.again" class="input" type="password" autocomplete="new-password" required /></label>
        <label class="check"><input v-model="add.admin" type="checkbox" /> Admin: can change how the home is set up</label>
        <p v-if="add.error" class="error" role="alert">{{ add.error }}</p>
        <div class="row">
          <button class="btn btn-ghost" type="button" @click="adding = false">Cancel</button>
          <button class="btn btn-primary" type="submit" :disabled="add.busy">{{ add.busy ? 'Adding…' : 'Add' }}</button>
        </div>
      </form>
    </Sheet>

    <Sheet :open="!!editing" labelledby="edit-title" @close="editing = null">
      <div v-if="editing" class="sheet-form" data-testid="edit-sheet">
        <header class="top">
          <h2 id="edit-title">{{ editing.name }}</h2>
          <button class="icon-btn" type="button" aria-label="Close" @click="editing = null"><Icon name="close" /></button>
        </header>

        <form class="part" data-testid="edit-details" @submit.prevent="saveDetails">
          <label class="field"><span>Name</span><input v-model="edit.name" class="input" required maxlength="64" /></label>
          <fieldset class="roles" :disabled="locked">
            <legend>Role</legend>
            <label><input v-model="edit.admin" type="radio" :value="true" name="role" /> Admin</label>
            <label><input v-model="edit.admin" type="radio" :value="false" name="role" /> Member</label>
          </fieldset>
          <label class="check"><input v-model="edit.active" type="checkbox" :disabled="locked" data-testid="active" /> Can sign in</label>
          <p v-if="locked" class="hint">{{ editing.is_owner ? 'The owner is always an admin, and can always sign in.' : 'You can’t take away your own access.' }}</p>
          <div class="row"><button class="btn btn-primary" type="submit" :disabled="edit.busy">Save</button></div>
        </form>

        <p v-if="ownersSignIn" class="part hint" data-testid="owners-sign-in">Only the owner changes the owner’s username and password.</p>
        <form v-else class="part" data-testid="edit-password" @submit.prevent="savePassword">
          <h3>{{ editing.username ? 'Set a new password' : 'Give them a username and password' }}</h3>
          <p v-if="editing.username" class="hint">They’re signed out everywhere and sign in with the new one.</p>
          <label v-if="!editing.username" class="field"><span>Username</span><input v-model="edit.username" class="input" autocomplete="off" autocapitalize="none" spellcheck="false" required /></label>
          <label class="field"><span>Password</span><input v-model="edit.password" class="input" type="password" autocomplete="new-password" required /></label>
          <label class="field"><span>Password again</span><input v-model="edit.again" class="input" type="password" autocomplete="new-password" required /></label>
          <div class="row"><button class="btn" type="submit" :disabled="edit.busy">{{ editing.username ? 'Set password' : 'Save' }}</button></div>
        </form>

        <form v-if="editing.username && !ownersSignIn" class="part" data-testid="edit-username" @submit.prevent="saveUsername">
          <label class="field"><span>Username</span><input v-model="edit.username" class="input" autocomplete="off" autocapitalize="none" spellcheck="false" required /></label>
          <div class="row"><button class="btn" type="submit" :disabled="edit.busy || edit.username.trim().toLowerCase() === editing.username">Change username</button></div>
        </form>

        <p v-if="edit.error" class="error" role="alert">{{ edit.error }}</p>

        <div v-if="!locked" class="part remove">
          <template v-if="!edit.confirmRemove">
            <button class="btn btn-ghost danger" type="button" data-testid="remove" @click="edit.confirmRemove = true"><Icon name="trash" :size="16" />Remove {{ editing.name }}</button>
          </template>
          <template v-else>
            <p>Remove {{ editing.name }}? Their password and tokens stop working at once.</p>
            <div class="row">
              <button class="btn btn-ghost" type="button" @click="edit.confirmRemove = false">Keep</button>
              <button class="btn btn-danger" type="button" data-testid="remove-confirm" :disabled="edit.busy" @click="remove">Remove</button>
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
  gap: 16px;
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
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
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
  border-radius: 50%;
  background: var(--accent-soft);
  color: var(--accent);
  font-weight: 800;
}
.name {
  display: grid;
  flex: 1;
  min-width: 0;
}
.name small {
  color: var(--ink-muted);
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
  font-weight: 700;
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
