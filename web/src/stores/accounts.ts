// The home's accounts (Settings › Accounts), with Home Assistant's own commands: `config/auth/*` for the accounts and
// `config/auth_provider/homeassistant/*` for their usernames and passwords (docs/accounts.md). Admins manage everyone;
// everybody can change their own password.
import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { HassCommandError } from '@/ha/client'
import { canceled, createPasskey } from '@/ha/passkeys'
import { useHass } from './hass'
import { t } from '@/i18n'

export const ADMIN_GROUP = 'system-admin'
export const USERS_GROUP = 'system-users'
export const MIN_PASSWORD = 8

export interface Account {
  id: string
  username: string | null
  name: string
  is_owner: boolean
  is_active: boolean
  system_generated: boolean
  group_ids: string[]
}

export interface Me {
  id: string
  name: string
  is_owner: boolean
  is_admin: boolean
  /** Signs in with a username and password. */
  hasPassword: boolean
  setupRequired?: boolean
}

/** One of your passkeys. */
export interface Passkey {
  id: string
  name: string
  /** The address it works at. */
  rp_id: string
  created_at: string
  last_used_at: string | null
}

export const isAdmin = (a: Account) => a.group_ids.includes(ADMIN_GROUP)

/** A server's message as a sentence: "a password needs …" → "A password needs …." */
export function sentence(e: unknown): string {
  const m = (e instanceof Error ? e.message : String(e)).replace(/^invalid( (format|argument))?:\s*/i, '').trim()
  if (!m) return t('ac.e_failed')
  const s = m[0]!.toUpperCase() + m.slice(1)
  return /[.!?]$/.test(s) ? s : `${s}.`
}

export const useAccounts = defineStore('accounts', () => {
  const hass = useHass()
  const list = ref<Account[]>([])
  const me = ref<Me | null>(null)
  /** null = not asked yet; false = this account can't see the others (not an admin), or the server has no accounts. */
  const canManage = ref<boolean | null>(null)
  const loading = ref(false)
  const needsSetup = computed(() => {
    const people = list.value.filter((a) => !a.system_generated)
    return canManage.value === true && me.value?.setupRequired === true && me.value.is_owner && !me.value.hasPassword &&
      people.length === 1 && people[0]?.id === me.value.id
  })
  const passkeys = ref<Passkey[]>([])
  /** The server keeps passkeys (Runewatt does; Home Assistant doesn't). */
  const passkeysOn = ref(false)

  const send = <T = unknown>(msg: Record<string, unknown>) => {
    const c = hass.conn
    if (!c) return Promise.reject(new Error(t('aus.not_connected')))
    return c.sendMessagePromise<T>(msg as { type: string })
  }

  async function refresh() {
    const connection = hass.conn
    if (!connection) return
    loading.value = true
    try {
      const u = await connection.sendMessagePromise<{ id: string; name: string; is_owner: boolean; is_admin: boolean; runewatt_setup_required?: boolean; credentials?: { auth_provider_type: string }[] }>({
        type: 'auth/current_user',
      })
      if (connection !== hass.conn) return
      me.value = {
        id: u.id,
        name: u.name,
        is_owner: u.is_owner,
        is_admin: u.is_admin,
        hasPassword: (u.credentials ?? []).some((c) => c.auth_provider_type === 'homeassistant'),
        setupRequired: u.runewatt_setup_required === true,
      }
      if (u.is_admin) {
        const people = await connection.sendMessagePromise<Account[]>({ type: 'config/auth/list' })
        if (connection !== hass.conn) return
        list.value = people
        canManage.value = true
      } else canManage.value = false
    } catch (e) {
      if (connection !== hass.conn) return
      if (e instanceof HassCommandError && (e.code === 'unauthorized' || e.code === 'unknown_command')) canManage.value = false
      else throw e
    } finally {
      if (connection === hass.conn) loading.value = false
    }
  }

  /** Each answers null when it worked, or what went wrong. */
  async function attempt(f: () => Promise<unknown>): Promise<string | null> {
    try {
      await f()
      return null
    } catch (e) {
      return sentence(e)
    }
  }

  async function reload() {
    list.value = await send<Account[]>({ type: 'config/auth/list' })
  }

  function add(p: { name: string; username: string; password: string; admin: boolean }) {
    return attempt(async () => {
      const { user } = await send<{ user: Account }>({ type: 'config/auth/create', name: p.name, group_ids: [p.admin ? ADMIN_GROUP : USERS_GROUP] })
      try {
        await send({ type: 'config/auth_provider/homeassistant/create', user_id: user.id, username: p.username, password: p.password })
      } catch (e) {
        // Don't leave an account behind that nobody can sign in to.
        await send({ type: 'config/auth/delete', user_id: user.id }).catch(() => {})
        throw e
      }
      await reload()
    })
  }

  function update(id: string, p: { name?: string; is_active?: boolean; admin?: boolean }) {
    return attempt(async () => {
      await send({
        type: 'config/auth/update',
        user_id: id,
        ...(p.name !== undefined && { name: p.name }),
        ...(p.is_active !== undefined && { is_active: p.is_active }),
        ...(p.admin !== undefined && { group_ids: [p.admin ? ADMIN_GROUP : USERS_GROUP] }),
      })
      await reload()
    })
  }

  /** A first username and password, or a new password (which signs them out everywhere). */
  function setPassword(a: Account, password: string, username?: string) {
    return attempt(async () => {
      if (a.username === null) await send({ type: 'config/auth_provider/homeassistant/create', user_id: a.id, username: username ?? '', password })
      else await send({ type: 'config/auth_provider/homeassistant/admin_change_password', user_id: a.id, password })
      await reload()
      if (a.id === me.value?.id && me.value) me.value = { ...me.value, hasPassword: true, setupRequired: false }
    })
  }

  function setUsername(a: Account, username: string) {
    return attempt(async () => {
      await send({ type: 'config/auth_provider/homeassistant/admin_change_username', user_id: a.id, username })
      await reload()
    })
  }

  function remove(a: Account) {
    return attempt(async () => {
      await send({ type: 'config/auth/delete', user_id: a.id })
      list.value = list.value.filter((x) => x.id !== a.id)
    })
  }

  function changeOwnPassword(current: string, next: string) {
    return attempt(async () => {
      try {
        await send({ type: 'config/auth_provider/homeassistant/change_password', current_password: current, new_password: next })
      } catch (e) {
        if (e instanceof HassCommandError && e.code === 'invalid_current_password') throw new Error(t('ac.e_current'))
        throw e
      }
    })
  }

  async function refreshPasskeys() {
    try {
      passkeys.value = await send<Passkey[]>({ type: 'runewatt/passkeys/list' })
      passkeysOn.value = true
    } catch {
      passkeys.value = [] // a Home Assistant server: no passkeys
      passkeysOn.value = false
    }
  }

  /** Make a passkey on this device and keep it. Answers null when it worked, '' when the person canceled. */
  async function addPasskey(name: string): Promise<string | null> {
    try {
      const options = await send<Record<string, unknown>>({ type: 'runewatt/passkeys/add/start', origin: location.origin })
      const credential = await createPasskey(options)
      await send({ type: 'runewatt/passkeys/add/finish', credential, name })
      await refreshPasskeys()
      return null
    } catch (e) {
      if (canceled(e)) return ''
      if (e instanceof DOMException && e.name === 'InvalidStateError') return t('ac.pk_exists')
      return sentence(e)
    }
  }

  function renamePasskey(id: string, name: string) {
    return attempt(async () => {
      await send({ type: 'runewatt/passkeys/rename', passkey_id: id, name })
      await refreshPasskeys()
    })
  }

  function removePasskey(id: string) {
    return attempt(async () => {
      await send({ type: 'runewatt/passkeys/delete', passkey_id: id })
      passkeys.value = passkeys.value.filter((p) => p.id !== id)
    })
  }

  return {
    list, me, canManage, loading, needsSetup, refresh, add, update, setPassword, setUsername, remove, changeOwnPassword,
    passkeys, passkeysOn, refreshPasskeys, addPasskey, renamePasskey, removePasskey,
  }
})
