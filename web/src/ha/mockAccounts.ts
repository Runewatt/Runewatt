// The demo house's accounts: `auth/current_user`, `config/auth/*` and `config/auth_provider/homeassistant/*`, kept in
// memory, with the server's rules (crates/runewatt-api/src/auth/accounts.rs). You're the owner.

const ADMIN = 'system-admin'
const USERS = 'system-users'

interface DemoAccount {
  id: string
  name: string
  username: string | null
  password: string | null
  is_owner: boolean
  is_active: boolean
  admin: boolean
}

export class AccountsError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

const invalid = (m: string) => new AccountsError('invalid_format', m)

export class AccountsMock {
  private next = 4
  private accounts: DemoAccount[] = [
    { id: 'u1', name: 'Sam Rivera', username: 'sam', password: 'demo-house', is_owner: true, is_active: true, admin: true },
    { id: 'u2', name: 'Jordan', username: 'jordan', password: 'demo-house', is_owner: false, is_active: true, admin: false },
    { id: 'u3', name: 'Riley', username: null, password: null, is_owner: false, is_active: false, admin: false },
  ]
  private readonly me = 'u1'
  private phones = [
    { webhook_id: 'demo-pixel', user_id: 'u1', device_name: 'Pixel 8', app_name: 'Home Assistant', app_version: '2026.11.1', manufacturer: 'Google', model: 'Pixel 8', os_name: 'Android', os_version: '16', created: '2026-11-28T09:12:00Z', sensors: 14, device_tracker: null, signed_in: true, notify: 'notify.mobile_app_pixel_8' },
    { webhook_id: 'demo-iphone', user_id: 'u2', device_name: 'Jordan’s iPhone', app_name: 'Home Assistant', app_version: '2026.11', manufacturer: 'Apple', model: 'iPhone 16', os_name: 'iOS', os_version: '26.1', created: '2026-11-28T10:40:00Z', sensors: 9, device_tracker: null, signed_in: true, notify: 'notify.mobile_app_jordans_iphone' },
  ]
  private persons = [
    { id: 'p-alex', name: 'Alex', user_id: null as string | null, device_trackers: [] as string[], picture: null },
    { id: 'p-sam', name: 'Sam Rivera', user_id: 'u1' as string | null, device_trackers: ['device_tracker.pixel_8'], picture: null },
    { id: 'p-jordan', name: 'Jordan', user_id: 'u2' as string | null, device_trackers: [] as string[], picture: null },
  ]
  private passkeys = [
    { id: 'pk-demo-phone', user_id: 'u1', name: 'Safari on iPhone', rp_id: 'runewatt.github.io', created_at: '2026-10-02T18:20:00Z', last_used_at: '2026-11-20T07:41:00Z' },
  ]

  private json(a: DemoAccount) {
    return {
      id: a.id,
      username: a.username,
      name: a.name,
      is_owner: a.is_owner,
      is_active: a.is_active,
      local_only: false,
      system_generated: false,
      group_ids: [a.admin ? ADMIN : USERS],
      credentials: a.username ? [{ type: 'homeassistant' }] : [],
    }
  }

  private find(id: unknown): DemoAccount {
    const a = this.accounts.find((x) => x.id === id)
    if (!a) throw new AccountsError('not_found', 'no such account')
    return a
  }

  /** An account whose username and password the caller may set: the owner's are the owner's alone. */
  private ownersOwn(id: unknown): DemoAccount {
    const a = this.find(id)
    if (a.is_owner && a.id !== this.me) throw new AccountsError('unauthorized', 'only the owner changes the owner’s username and password')
    return a
  }

  private static username(u: unknown): string {
    const s = String(u ?? '').trim().toLowerCase()
    if (!s || s.length > 64 || /\s/.test(s)) throw invalid('a username is 1 to 64 characters, without spaces')
    return s
  }

  private static password(p: unknown): string {
    const s = String(p ?? '')
    if ([...s].length < 8) throw invalid('a password needs at least 8 characters')
    return s
  }

  private static name(n: unknown): string {
    const s = String(n ?? '').trim()
    if (!s || s.length > 64) throw invalid('a name is 1 to 64 printable characters')
    return s
  }

  private taken(username: string, except?: string) {
    if (this.accounts.some((a) => a.username === username && a.id !== except)) throw invalid('that username is taken')
  }

  /** Answers the command, or undefined when it isn't one of these. */
  handle(msg: Record<string, unknown>): unknown {
    switch (msg.type) {
      case 'auth/current_user': {
        const a = this.find(this.me)
        return {
          id: a.id,
          name: a.name,
          is_owner: a.is_owner,
          is_admin: a.admin,
          credentials: a.username ? [{ auth_provider_type: 'homeassistant', auth_provider_id: null }] : [],
          mfa_modules: [],
        }
      }
      case 'config/auth/list':
        return [...this.accounts].sort((a, b) => Number(b.is_owner) - Number(a.is_owner) || a.name.localeCompare(b.name)).map((a) => this.json(a))
      case 'config/auth/create': {
        const a: DemoAccount = {
          id: `u${this.next++}`,
          name: AccountsMock.name(msg.name),
          username: null,
          password: null,
          is_owner: false,
          is_active: true,
          admin: Array.isArray(msg.group_ids) && msg.group_ids.includes(ADMIN),
        }
        this.accounts.push(a)
        // Every account gets a person, as on the server (crates/runewatt-server/src/person.rs).
        this.persons.push({ id: `p${this.next++}`, name: a.name, user_id: a.id, device_trackers: [], picture: null })
        return { user: this.json(a) }
      }
      case 'config/auth/update': {
        const a = this.find(msg.user_id)
        const admin = Array.isArray(msg.group_ids) ? msg.group_ids.includes(ADMIN) : undefined
        const active = typeof msg.is_active === 'boolean' ? msg.is_active : undefined
        if ((a.is_owner || a.id === this.me) && (admin === false || active === false))
          throw new AccountsError('unauthorized', a.is_owner ? 'the owner is always an admin, and always on' : 'you can’t take away your own access')
        if (msg.name !== undefined) a.name = AccountsMock.name(msg.name)
        if (admin !== undefined) a.admin = admin
        if (active !== undefined) a.is_active = active
        return { user: this.json(a) }
      }
      case 'config/auth/delete': {
        const a = this.find(msg.user_id)
        if (a.is_owner || a.id === this.me) throw new AccountsError('unauthorized', a.is_owner ? 'the owner can’t be removed' : 'you can’t remove yourself')
        this.accounts = this.accounts.filter((x) => x !== a)
        return null
      }
      case 'config/auth_provider/homeassistant/create': {
        const a = this.ownersOwn(msg.user_id)
        if (a.username) throw invalid('this account already has a username')
        const u = AccountsMock.username(msg.username)
        const p = AccountsMock.password(msg.password)
        this.taken(u)
        a.username = u
        a.password = p
        return null
      }
      case 'config/auth_provider/homeassistant/admin_change_password': {
        const a = this.ownersOwn(msg.user_id)
        if (!a.username) throw invalid('this account has no username yet')
        a.password = AccountsMock.password(msg.password)
        return null
      }
      case 'config/auth_provider/homeassistant/admin_change_username': {
        const a = this.ownersOwn(msg.user_id)
        if (!a.username) throw invalid('this account has no username yet')
        const u = AccountsMock.username(msg.username)
        this.taken(u, a.id)
        a.username = u
        return null
      }
      case 'config/auth_provider/homeassistant/change_password': {
        const a = this.find(this.me)
        if (!a.username) throw invalid('this account has no password')
        if (msg.current_password !== a.password) throw new AccountsError('invalid_current_password', 'The current password is wrong.')
        a.password = AccountsMock.password(msg.new_password)
        return null
      }
      case 'runewatt/passkeys/list':
        return this.passkeys.filter((p) => p.user_id === this.me).map(({ user_id: _, ...p }) => p)
      case 'runewatt/push/list':
        return []
      case 'runewatt/mobile_app/list':
        return this.phones.map((p) => ({ ...p, mine: p.user_id === this.me, user_name: this.find(p.user_id).name }))
      case 'runewatt/mobile_app/remove': {
        if (!this.phones.some((p) => p.webhook_id === msg.webhook_id)) throw new AccountsError('not_found', 'No such phone')
        this.phones = this.phones.filter((p) => p.webhook_id !== msg.webhook_id)
        return {}
      }
      case 'person/list':
        return { storage: structuredClone(this.persons), config: [] }
      case 'person/create':
      case 'person/update': {
        const p =
          msg.type === 'person/create'
            ? { id: `p${this.next++}`, name: '', user_id: null as string | null, device_trackers: [] as string[], picture: null }
            : this.persons.find((x) => x.id === msg.person_id)
        if (!p) throw new AccountsError('not_found', 'No such person')
        if (msg.name !== undefined || msg.type === 'person/create') p.name = AccountsMock.name(msg.name)
        if (msg.user_id !== undefined) {
          const u = msg.user_id as string | null
          if (u !== null) this.find(u)
          if (u && this.persons.some((x) => x.id !== p.id && x.user_id === u)) throw invalid('That account already belongs to another person')
          p.user_id = u
        }
        if (msg.device_trackers !== undefined) {
          const t = msg.device_trackers as string[]
          if (t.some((x) => !/^device_tracker\.[a-z0-9_]+$/.test(x))) throw invalid('trackers are device_tracker.<name>')
          p.device_trackers = [...new Set(t)]
        }
        if (msg.type === 'person/create') this.persons.push(p)
        return structuredClone(p)
      }
      case 'person/delete': {
        if (!this.persons.some((x) => x.id === msg.person_id)) throw new AccountsError('not_found', 'No such person')
        this.persons = this.persons.filter((x) => x.id !== msg.person_id)
        return null
      }
      case 'runewatt/push/key':
        throw new AccountsError('not_supported', 'the demo house can’t send notifications: your own Runewatt can')
      case 'runewatt/passkeys/add/start':
        throw new AccountsError('not_supported', 'the demo house can’t keep passkeys: your own Runewatt can')
      case 'runewatt/passkeys/rename': {
        const p = this.passkeys.find((x) => x.id === msg.passkey_id && x.user_id === this.me)
        if (!p) throw new AccountsError('not_found', 'no such passkey')
        p.name = AccountsMock.name(msg.name)
        return p
      }
      case 'runewatt/passkeys/delete': {
        if (!this.passkeys.some((x) => x.id === msg.passkey_id && x.user_id === this.me)) throw new AccountsError('not_found', 'no such passkey')
        this.passkeys = this.passkeys.filter((x) => x.id !== msg.passkey_id)
        return null
      }
      default:
        return undefined
    }
  }
}
