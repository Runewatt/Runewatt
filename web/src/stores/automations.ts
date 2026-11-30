import { defineStore } from 'pinia'
import { computed, ref, watch } from 'vue'
import { HassCommandError } from '@/ha/client'
import type {
  AutomationDetail,
  AutomationDoc,
  AutomationSummary,
  DryRunResult,
  HomeMode,
  ReplayResult,
  RunSearch,
  SaveResult,
  Trace,
  TraceSummary,
  ValidateResult,
  Version,
} from '@/automations/types'
import { HOME_MODE_ENTITY, TRACE_PAGE } from '@/automations/types'
import { useHass } from './hass'
import { useToasts } from './toasts'
import { t } from '@/i18n'

const message = (e: unknown) => (e instanceof Error ? e.message : String(e))

export const useAutomations = defineStore('automations', () => {
  const hass = useHass()
  const toasts = useToasts()
  const list = ref<AutomationSummary[]>([])
  /** null = not asked yet; false = this server has no automations API. */
  const supported = ref<boolean | null>(null)
  const loading = ref(false)

  /** Drafts proposed with automations:propose, waiting for someone to review them. */
  const proposals = computed(() => list.value.filter((a) => a.proposed))

  async function send<T>(msg: Record<string, unknown>): Promise<T> {
    const c = hass.conn
    if (!c) throw new Error(t('aus.not_connected'))
    return c.sendMessagePromise<T>(msg as { type: string })
  }

  async function refresh() {
    if (!hass.conn) return
    loading.value = true
    try {
      list.value = await send<AutomationSummary[]>({ type: 'runewatt/automations/list' })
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

  const get = (id: string) => send<AutomationDetail>({ type: 'runewatt/automations/get', automation_id: id })

  /** Save; the result says whether it went live or was kept as the pending version. */
  async function save(doc: AutomationDoc, opts: { enabled?: boolean; pending?: boolean } = {}): Promise<SaveResult | null> {
    try {
      const r = await send<SaveResult>({ type: 'runewatt/automations/save', automation: doc, ...opts })
      void refresh()
      return r
    } catch (e) {
      toasts.push(message(e), 'error')
      return null
    }
  }

  /** Problems and permissions, without saving. */
  async function validate(doc: AutomationDoc): Promise<ValidateResult | null> {
    try {
      return await send<ValidateResult>({ type: 'runewatt/automations/validate', automation: doc })
    } catch (e) {
      return { valid: false, problems: [{ path: '', message: message(e), severity: 'error' }] }
    }
  }

  async function dryRun(body: Record<string, unknown>): Promise<DryRunResult | string> {
    try {
      return await send<DryRunResult>({ type: 'runewatt/automations/dry_run', ...body })
    } catch (e) {
      return message(e)
    }
  }

  async function replay(body: Record<string, unknown>): Promise<ReplayResult | string> {
    try {
      return await send<ReplayResult>({ type: 'runewatt/automations/replay', ...body })
    } catch (e) {
      return message(e)
    }
  }

  async function act<T>(msg: Record<string, unknown>, done?: string): Promise<T | null> {
    try {
      const r = await send<T>(msg)
      if (done) toasts.push(done, 'success')
      void refresh()
      return r
    } catch (e) {
      toasts.push(message(e), 'error')
      return null
    }
  }

  const remove = (id: string) => act<{ deleted: boolean }>({ type: 'runewatt/automations/delete', automation_id: id }, t('aus.deleted'))
  const discardPending = (id: string) => act<{ deleted: boolean }>({ type: 'runewatt/automations/discard_pending', automation_id: id }, t('aus.discarded'))
  const setEnabled = (id: string, enabled: boolean, done?: string) =>
    act<{ enabled: boolean }>({ type: 'runewatt/automations/enable', automation_id: id, enabled }, done ?? (enabled ? t('aue.turned_on') : t('aus.turned_off')))
  const trigger = (id: string) => act<{ run_id: string }>({ type: 'runewatt/automations/trigger', automation_id: id }, t('aus.started'))

  /** Runs newest first; `before` (a run id) pages back. */
  const traces = (id: string, before?: string, limit = TRACE_PAGE) =>
    send<TraceSummary[]>({ type: 'runewatt/automations/traces', automation_id: id, limit, ...(before ? { before } : {}) }).catch(() => [] as TraceSummary[])
  const trace = (id: string, runId: string) => send<Trace>({ type: 'runewatt/automations/trace', automation_id: id, run_id: runId })
  const versions = (id: string) => send<Version[]>({ type: 'runewatt/automations/versions', automation_id: id }).catch(() => [] as Version[])
  /** Runs across automations by time, outcome and entity (see `RunSearch`). */
  const searchRuns = (q: { entity_id?: string; start?: string; end?: string; outcome?: string; limit?: number }) =>
    send<RunSearch>({ type: 'runewatt/automations/search_runs', ...q })

  // ---- the home mode
  const mode = computed(() => hass.entities[HOME_MODE_ENTITY]?.state as HomeMode | undefined)
  async function setMode(m: HomeMode) {
    try {
      await hass.conn!.callService('select', 'select_option', { option: m }, { entity_id: HOME_MODE_ENTITY })
    } catch (e) {
      toasts.push(message(e), 'error')
    }
  }

  watch(
    () => hass.conn,
    () => {
      list.value = []
      supported.value = null
    },
  )

  return { list, supported, loading, proposals, refresh, get, save, validate, dryRun, replay, remove, discardPending, setEnabled, trigger, traces, trace, versions, searchRuns, mode, setMode }
})
