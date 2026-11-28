// Notifications on this device (docs/notifications.md): turning them on subscribes this browser
// with the server's key (Web Push) and gives the subscription to the server, which sends to it
// with the notify.runewatt action. The service worker (sw.template.js) shows them.
import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { useHass } from '@/stores/hass'
import { sentence } from '@/stores/accounts'
import { base64url } from '@/ha/passkeys'
import { app, installHow, runningInstalled } from '@/pwa'

/** A device you get notifications on. */
export interface PushDevice {
  id: string
  name: string
  /** Who runs its push service: Google, Mozilla, Apple, Microsoft. */
  service: string
  endpoint: string
  created_at: string
  last_sent_at: string | null
}

/** Why this device can't get notifications, in words for the person; null when it can. */
export function notificationsProblem(): string | null {
  if (typeof window === 'undefined' || !window.isSecureContext)
    return 'Notifications need a secure page: an https address, or localhost on the computer Runewatt runs on.'
  if (!('serviceWorker' in navigator) || !('PushManager' in window) || !('Notification' in window)) {
    if (installHow() === 'ios' && !runningInstalled())
      return 'On an iPhone or iPad, install Runewatt first (see above), then turn notifications on in the installed app.'
    return 'This browser can’t get notifications.'
  }
  if (!app.worker)
    return import.meta.env.DEV ? 'Notifications need the built app, not the development server.' : 'Notifications start once the app has finished loading. Reload the page.'
  if (Notification.permission === 'denied') return 'Notifications are blocked for this site. Allow them in the browser’s site settings, then try again.'
  return null
}

const sameKey = (a: ArrayBuffer | null | undefined, b: string) => !!a && base64url.encode(a) === b

/** This browser's subscription to the server with `publicKey`, made if it has none. */
async function subscribe(publicKey: string): Promise<PushSubscriptionJSON> {
  const reg = await navigator.serviceWorker.ready
  let sub = await reg.pushManager.getSubscription()
  // One made with another server's key can't be used for this one.
  if (sub && !sameKey(sub.options.applicationServerKey, publicKey)) {
    await sub.unsubscribe()
    sub = null
  }
  sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: base64url.decode(publicKey) })
  return sub.toJSON()
}

async function browserSubscription(): Promise<PushSubscription | null> {
  if (!app.worker || !('serviceWorker' in navigator)) return null
  const reg = await navigator.serviceWorker.ready
  return (await reg.pushManager?.getSubscription()) ?? null
}

export const useNotifications = defineStore('notifications', () => {
  const hass = useHass()
  const devices = ref<PushDevice[]>([])
  /** null = not asked yet; false = the server doesn't send notifications (Home Assistant). */
  const supported = ref<boolean | null>(null)
  /** This browser's subscription, if it has one. */
  const endpoint = ref<string | null>(null)
  const thisDevice = computed(() => devices.value.find((d) => d.endpoint === endpoint.value) ?? null)

  const send = <T = unknown>(msg: Record<string, unknown>) => {
    const c = hass.conn
    if (!c) return Promise.reject(new Error('Not connected.'))
    return c.sendMessagePromise<T>(msg as { type: string })
  }

  async function refresh() {
    try {
      devices.value = await send<PushDevice[]>({ type: 'runewatt/push/list' })
      supported.value = true
    } catch {
      devices.value = []
      supported.value = false
    }
    endpoint.value = (await browserSubscription().catch(() => null))?.endpoint ?? null
  }

  /** Turn notifications on here, as `name`. Answers null when it worked, '' when the person said no, or why not. */
  async function turnOn(name: string): Promise<string | null> {
    try {
      const allowed = await Notification.requestPermission()
      if (allowed === 'denied') return 'Notifications are blocked for this site. Allow them in the browser’s site settings, then try again.'
      if (allowed !== 'granted') return ''
      const { public_key } = await send<{ public_key: string }>({ type: 'runewatt/push/key' })
      const subscription = await subscribe(public_key)
      await send({ type: 'runewatt/push/subscribe', subscription, name })
      await refresh()
      return null
    } catch (e) {
      return sentence(e)
    }
  }

  /** Stop notifications on a device; this browser's subscription goes too when it's this one. */
  async function remove(d: PushDevice): Promise<string | null> {
    try {
      await send({ type: 'runewatt/push/delete', device_id: d.id })
      if (d.endpoint === endpoint.value) {
        await (await browserSubscription())?.unsubscribe()
        endpoint.value = null
      }
      devices.value = devices.value.filter((x) => x.id !== d.id)
      return null
    } catch (e) {
      return sentence(e)
    }
  }

  async function test(d: PushDevice): Promise<string | null> {
    try {
      await send({ type: 'runewatt/push/test', device_id: d.id })
      return null
    } catch (e) {
      await refresh() // a device whose subscription was gone has been removed
      return sentence(e)
    }
  }

  async function rename(d: PushDevice, name: string): Promise<string | null> {
    try {
      const out = await send<PushDevice>({ type: 'runewatt/push/rename', device_id: d.id, name })
      devices.value = devices.value.map((x) => (x.id === d.id ? out : x))
      return null
    } catch (e) {
      return sentence(e)
    }
  }

  return { devices, supported, endpoint, thisDevice, refresh, turnOn, remove, test, rename }
})
