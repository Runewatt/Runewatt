// Phones running Home Assistant's app (docs/mobile-app.md): the server keeps them
// (`runewatt/mobile_app/*`); this lists yours, or everyone's for an admin, and removes them.
import { defineStore } from 'pinia'
import { ref } from 'vue'
import { useHass } from '@/stores/hass'
import { sentence } from '@/stores/accounts'

export interface Phone {
  webhook_id: string
  user_id: string
  user_name: string | null
  /** Registered by this account. */
  mine: boolean
  device_name: string
  app_name: string
  app_version: string
  manufacturer: string
  model: string
  os_name: string
  os_version: string | null
  created: string
  sensors: number
  device_tracker: string | null
  /** Its session is still on; signed out, it has to be added again from the app. */
  signed_in: boolean
}

export const usePhones = defineStore('phones', () => {
  const hass = useHass()
  const phones = ref<Phone[]>([])
  /** null = not asked yet; false = this server has no phone apps (Home Assistant answers differently). */
  const supported = ref<boolean | null>(null)

  const send = <T = unknown>(msg: Record<string, unknown>) => {
    const c = hass.conn
    if (!c) return Promise.reject(new Error('Not connected.'))
    return c.sendMessagePromise<T>(msg as { type: string })
  }

  async function refresh() {
    try {
      phones.value = await send<Phone[]>({ type: 'runewatt/mobile_app/list' })
      supported.value = true
    } catch {
      phones.value = []
      supported.value = false
    }
  }

  /** Remove a phone and its entities. Answers null when it worked, or why not. */
  async function remove(p: Phone): Promise<string | null> {
    try {
      await send({ type: 'runewatt/mobile_app/remove', webhook_id: p.webhook_id })
      phones.value = phones.value.filter((x) => x.webhook_id !== p.webhook_id)
      return null
    } catch (e) {
      return sentence(e)
    }
  }

  return { phones, supported, refresh, remove }
})
