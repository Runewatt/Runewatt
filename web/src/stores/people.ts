// People (`person.*`, docs/people.md): who lives here, their account, and the trackers that say where they
// are. Home Assistant's `person/*` commands; changing them is for admins.
import { defineStore } from 'pinia'
import { ref } from 'vue'
import { useHass } from '@/stores/hass'
import { sentence } from '@/stores/accounts'
import { t } from '@/i18n'

export interface Person {
  id: string
  name: string
  user_id: string | null
  device_trackers: string[]
  picture?: string | null
}

export type PersonFields = Pick<Person, 'name' | 'user_id' | 'device_trackers'>

export const usePeople = defineStore('people', () => {
  const hass = useHass()
  const list = ref<Person[]>([])
  /** null = not asked yet; false = this server has no people. */
  const supported = ref<boolean | null>(null)

  const send = <T = unknown>(msg: Record<string, unknown>) => {
    const c = hass.conn
    if (!c) return Promise.reject(new Error(t('aus.not_connected')))
    return c.sendMessagePromise<T>(msg as { type: string })
  }

  async function refresh() {
    try {
      list.value = (await send<{ storage: Person[] }>({ type: 'person/list' })).storage
      supported.value = true
    } catch {
      list.value = []
      supported.value = false
    }
  }

  /** Add a person (no id) or change one. Answers null when it worked, or why not. */
  async function save(fields: PersonFields, id?: string): Promise<string | null> {
    try {
      const p = id
        ? await send<Person>({ type: 'person/update', person_id: id, ...fields })
        : await send<Person>({ type: 'person/create', ...fields })
      list.value = id ? list.value.map((x) => (x.id === id ? p : x)) : [...list.value, p]
      return null
    } catch (e) {
      return sentence(e)
    }
  }

  async function remove(p: Person): Promise<string | null> {
    try {
      await send({ type: 'person/delete', person_id: p.id })
      list.value = list.value.filter((x) => x.id !== p.id)
      return null
    } catch (e) {
      return sentence(e)
    }
  }

  /** Where a person is, in words, from their `person.*` entity. */
  function whereIs(p: Person): string | null {
    const e = Object.values(hass.entities).find((s) => s.entity_id.startsWith('person.') && s.attributes.id === p.id)
    const s = e?.state
    if (!s || s === 'unknown' || s === 'unavailable') return null
    if (s === 'home') return t('ac.home')
    if (s === 'not_home') return t('ac.away')
    const zone = hass.entities[`zone.${s}`]?.attributes.friendly_name
    return t('ac.at', { zone: typeof zone === 'string' ? zone : s })
  }

  /** Whether a person is at home, from their `person.*` entity. */
  function isHome(p: Person): boolean {
    return Object.values(hass.entities).some((s) => s.entity_id.startsWith('person.') && s.attributes.id === p.id && s.state === 'home')
  }

  return { list, supported, refresh, save, remove, whereIs, isHome }
})
