import { defineStore } from 'pinia'
import { ref } from 'vue'
import { HassCommandError } from '@/ha/client'
import type { ActivityEntry } from '@/tokens/activity'
import { DEFAULT_SCOPES, descendants, type CreateTokenRequest, type CreateTokenResult, type ScopeInfo, type TokenRecord } from '@/tokens/model'
import { t } from '@/i18n'
import { useHass } from './hass'
import { useToasts } from './toasts'

const unsupported = (e: unknown) => e instanceof HassCommandError && (e.code === 'unknown_command' || e.code === 'not_found')

export const useTokens = defineStore('tokens', () => {
  const hass = useHass()
  const toasts = useToasts()
  const list = ref<TokenRecord[]>([])
  const scopes = ref<ScopeInfo[]>(DEFAULT_SCOPES)
  /** null = not asked yet, false = this server has no token API (older Runewatt or Home Assistant). */
  const supported = ref<boolean | null>(null)
  const loading = ref(false)

  async function refresh() {
    const c = hass.conn
    if (!c) return
    loading.value = true
    try {
      list.value = await c.sendMessagePromise<TokenRecord[]>({ type: 'runewatt/tokens/list' })
      supported.value = true
      scopes.value = await c.sendMessagePromise<ScopeInfo[]>({ type: 'runewatt/tokens/scopes' }).catch(() => DEFAULT_SCOPES)
    } catch (e) {
      if (unsupported(e)) supported.value = false
      else toasts.push(e instanceof Error ? e.message : String(e), 'error')
    } finally {
      loading.value = false
    }
  }

  async function create(req: CreateTokenRequest): Promise<CreateTokenResult | null> {
    const c = hass.conn
    if (!c) return null
    try {
      const res = await c.sendMessagePromise<CreateTokenResult>({ type: 'runewatt/tokens/create', ...req })
      list.value = [res.record, ...list.value.filter((t) => t.id !== res.record.id)]
      return res
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return null
    }
  }

  async function revoke(id: string): Promise<boolean> {
    const c = hass.conn
    if (!c) return false
    const name = list.value.find((x) => x.id === id)?.name ?? t('tv.a_token')
    try {
      await c.sendMessagePromise({ type: 'runewatt/tokens/revoke', token_id: id })
      // The server revokes the tokens it minted too.
      const gone = new Set([id, ...descendants(list.value, id).map((t) => t.id)])
      list.value = list.value.filter((t) => !gone.has(t.id))
      toasts.push(t('tv.revoked', { name }), 'success')
      return true
    } catch (e) {
      toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return false
    }
  }

  /** What a token did recently (newest first); null when the server has no activity log. */
  async function activity(tokenId: string, limit = 50): Promise<ActivityEntry[] | null> {
    const c = hass.conn
    if (!c) return null
    try {
      return await c.sendMessagePromise<ActivityEntry[]>({ type: 'runewatt/activity/list', token_id: tokenId, limit })
    } catch (e) {
      if (!unsupported(e)) toasts.push(e instanceof Error ? e.message : String(e), 'error')
      return null
    }
  }

  return { list, scopes, supported, loading, refresh, create, revoke, activity }
})
