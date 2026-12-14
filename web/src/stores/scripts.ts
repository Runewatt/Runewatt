import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { HassCommandError } from '@/ha/client'
import type { TraceSummary, Trace } from '@/automations/types'
import type { ScriptDoc, ScriptSaveResult, ScriptSummary, ScriptValidateResult } from '@/scripts/types'
import { useHass } from './hass'
import { useToasts } from './toasts'
import { t } from '@/i18n'
import { RESERVED_IDS } from '@/scripts/model'
import { copyName, freeId, useTrash } from '@/utils/trash'

const message = (e: unknown) => (e instanceof Error ? e.message : String(e))

export const useScripts = defineStore('scripts', () => {
  const hass = useHass()
  const toasts = useToasts()
  const list = ref<ScriptSummary[]>([])
  /** null = not asked yet; false = this server has no scripts API. */
  const supported = ref<boolean | null>(null)
  const loading = ref(false)

  async function send<T>(msg: Record<string, unknown>): Promise<T> {
    const c = hass.conn
    if (!c) throw new Error(t('aus.not_connected'))
    return c.sendMessagePromise<T>(msg as { type: string })
  }

  /** Only the newest list request's answer is kept: an older one can arrive after it. */
  let asked = 0
  async function refresh() {
    if (!hass.conn) return
    const mine = ++asked
    loading.value = true
    try {
      const got = await send<ScriptSummary[]>({ type: 'runewatt/scripts/list' })
      if (mine !== asked) return
      list.value = got
      supported.value = true
    } catch (e) {
      if (e instanceof HassCommandError && e.code === 'unknown_command') supported.value = false
      else if (e instanceof HassCommandError && e.code === 'unauthorized') {
        supported.value = true
        list.value = []
      } else toasts.push(message(e), 'error')
    } finally {
      if (mine === asked) loading.value = false
    }
  }

  const get = (id: string) => send<ScriptSummary>({ type: 'runewatt/scripts/get', script_id: id })

  /** Save; null (with a toast) when it was refused. */
  async function save(id: string, doc: ScriptDoc): Promise<ScriptSaveResult | null> {
    try {
      const r = await send<ScriptSaveResult>({ type: 'runewatt/scripts/save', script_id: id, script: doc })
      void refresh()
      return r
    } catch (e) {
      toasts.push(message(e), 'error')
      return null
    }
  }

  /** Problems and permissions, without saving. */
  async function validate(doc: ScriptDoc): Promise<ScriptValidateResult> {
    try {
      return await send<ScriptValidateResult>({ type: 'runewatt/scripts/validate', script: doc })
    } catch (e) {
      return { valid: false, problems: [{ path: '', message: message(e), severity: 'error' }], scopes: null }
    }
  }

  const trash = useTrash('scripts', send, refresh)
  /** Delete (kept as recently deleted, with Undo in the toast). */
  const remove = (id: string) => trash.remove(id, list.value.find((x) => x.id === id)?.config.alias || id)

  /** Save a copy under a new id; its id, or null. */
  async function duplicate(id: string): Promise<string | null> {
    try {
      const s = await get(id)
      const { id: _id, ...doc } = JSON.parse(JSON.stringify(s.config)) as ScriptDoc
      void _id
      const alias = copyName(String(doc.alias || id))
      if (!trash.items.value.length) await trash.load()
      const taken = (x: string) =>
        RESERVED_IDS.includes(x) || list.value.some((y) => y.id === x) || trash.items.value.some((y) => y.id === x) || !!hass.entities[`script.${x}`]
      const nid = freeId(alias, taken, 'script')
      await send({ type: 'runewatt/scripts/save', script_id: nid, script: { ...doc, alias } })
      void refresh()
      toasts.push(t('dup.made'), 'success')
      return nid
    } catch (e) {
      toasts.push(message(e), 'error')
      return null
    }
  }

  /** Start it with these fields, without waiting for it to finish (`script.turn_on`). */
  async function run(id: string, fields: Record<string, unknown> = {}): Promise<boolean> {
    try {
      await hass.conn!.callService('script', 'turn_on', { variables: fields }, { entity_id: `script.${id}` })
      toasts.push(t('aus.started'), 'success')
      setTimeout(() => void refresh(), 500)
      return true
    } catch (e) {
      toasts.push(message(e), 'error')
      return false
    }
  }

  async function stop(id: string): Promise<boolean> {
    try {
      await hass.conn!.callService('script', 'turn_off', {}, { entity_id: `script.${id}` })
      toasts.push(t('ok.stopped'), 'success')
      void refresh()
      return true
    } catch (e) {
      toasts.push(message(e), 'error')
      return false
    }
  }

  /** Recent runs, newest first (kept until the server restarts). */
  const traces = (id: string) => send<TraceSummary[]>({ type: 'runewatt/scripts/traces', script_id: id }).catch(() => [] as TraceSummary[])
  const trace = (id: string, runId: string) => send<Trace>({ type: 'runewatt/scripts/trace', script_id: id, run_id: runId })

  /** Whether it's running now, live from its entity. */
  const running = (s: ScriptSummary) => (hass.entities[s.entity_id]?.state ?? (s.running ? 'on' : 'off')) === 'on'

  watch(
    () => hass.conn,
    () => {
      list.value = []
      supported.value = null
    },
  )

  return { list, supported, loading, refresh, get, save, validate, remove, duplicate, trashed: trash.items, loadTrash: trash.load, restore: trash.restore, purge: trash.purge, run, stop, traces, trace, running }
})
