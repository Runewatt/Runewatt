import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { HassCommandError } from '@/ha/client'
import type { SceneDoc, SceneSaveResult, SceneSummary, SceneTarget, SceneValidateResult } from '@/scenes/types'
import { useHass } from './hass'
import { useToasts } from './toasts'
import { t } from '@/i18n'

const message = (e: unknown) => (e instanceof Error ? e.message : String(e))

export const useScenes = defineStore('scenes', () => {
  const hass = useHass()
  const toasts = useToasts()
  const list = ref<SceneSummary[]>([])
  /** null = not asked yet; false = this server has no scenes API. */
  const supported = ref<boolean | null>(null)
  const loading = ref(false)

  async function send<T>(msg: Record<string, unknown>): Promise<T> {
    const c = hass.conn
    if (!c) throw new Error(t('aus.not_connected'))
    return c.sendMessagePromise<T>(msg as { type: string })
  }

  async function refresh() {
    if (!hass.conn) return
    loading.value = true
    try {
      list.value = await send<SceneSummary[]>({ type: 'runewatt/scenes/list' })
      supported.value = true
    } catch (e) {
      if (e instanceof HassCommandError && e.code === 'unknown_command') supported.value = false
      else if (e instanceof HassCommandError && e.code === 'unauthorized') {
        supported.value = true
        list.value = []
      } else toasts.push(message(e), 'error')
    } finally {
      loading.value = false
    }
  }

  const get = (id: string) => send<SceneSummary>({ type: 'runewatt/scenes/get', scene_id: id })

  /** Save; null (with a toast) when it was refused. */
  async function save(id: string, doc: SceneDoc): Promise<SceneSaveResult | null> {
    try {
      const r = await send<SceneSaveResult>({ type: 'runewatt/scenes/save', scene_id: id, scene: doc })
      void refresh()
      return r
    } catch (e) {
      toasts.push(message(e), 'error')
      return null
    }
  }

  /** Problems and permissions, without saving. */
  async function validate(doc: SceneDoc): Promise<SceneValidateResult> {
    try {
      return await send<SceneValidateResult>({ type: 'runewatt/scenes/validate', scene: doc })
    } catch (e) {
      return { valid: false, problems: [{ path: '', message: message(e), severity: 'error' }], scopes: null }
    }
  }

  async function remove(id: string): Promise<boolean> {
    try {
      await send({ type: 'runewatt/scenes/delete', scene_id: id })
      toasts.push(t('aus.deleted'), 'success')
      void refresh()
      return true
    } catch (e) {
      toasts.push(message(e), 'error')
      return false
    }
  }

  /** These entities as they are now, written as a scene's entities. */
  async function capture(ids: string[]): Promise<Record<string, SceneTarget> | null> {
    try {
      return (await send<{ entities: Record<string, SceneTarget> }>({ type: 'runewatt/scenes/capture', entity_ids: ids })).entities
    } catch (e) {
      toasts.push(message(e), 'error')
      return null
    }
  }

  /** Turn it on (`scene.turn_on`). */
  async function activate(s: Pick<SceneSummary, 'entity_id'> & { name?: string }): Promise<boolean> {
    try {
      await hass.conn!.callService('scene', 'turn_on', {}, { entity_id: s.entity_id })
      toasts.push(`${s.name || s.entity_id} is on`, 'success')
      void refresh()
      return true
    } catch (e) {
      toasts.push(message(e), 'error')
      return false
    }
  }

  /** When it was last turned on, live from its entity. */
  const lastActivated = (s: SceneSummary) => {
    const st = hass.entities[s.entity_id]?.state
    return st && !Number.isNaN(Date.parse(st)) ? st : s.last_activated
  }

  watch(
    () => hass.conn,
    () => {
      list.value = []
      supported.value = null
    },
  )

  return { list, supported, loading, refresh, get, save, validate, remove, capture, activate, lastActivated }
})
