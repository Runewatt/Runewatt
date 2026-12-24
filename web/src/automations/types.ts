// What `runewatt/automations/*` takes and sends back. The replies are written from the server's
// own types (`crates/runewatt-server/src/web_types.rs`); the documents are described here.

export type {
  AutomationDetail,
  AutomationSummary,
  DiscardResult,
  DryRunResult,
  Editor,
  EnableResult,
  Missing,
  Outcome,
  PendingVersion,
  Problem,
  ReplayReport,
  ReplayResult,
  RunSearch,
  SaveResult,
  Severity,
  Status,
  Step,
  Trace,
  TraceSummary,
  TriggerInfo,
  TriggerResult,
  ValidateResult,
  Version,
} from '@/generated/automation-replies'

/** How many runs one page of `runewatt/automations/traces` asks for. */
export const TRACE_PAGE = 50

export type Block = Record<string, unknown>

/** An automation in Home Assistant's syntax. */
export interface AutomationDoc {
  id?: string
  alias?: string
  description?: string
  mode?: string
  max?: number
  variables?: Record<string, unknown>
  triggers?: Block[]
  conditions?: Block[]
  actions?: Block[]
  [k: string]: unknown
}

export const HOME_MODE_ENTITY = 'select.home_mode'
export const HOME_MODES = ['home', 'away', 'night', 'guests', 'vacation'] as const
export type HomeMode = (typeof HOME_MODES)[number]
