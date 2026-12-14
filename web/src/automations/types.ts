// The shapes `runewatt/automations/*` sends back (see crates/runewatt-server/src/automations.rs).

export type Severity = 'error' | 'warning'

/** How many runs one page of `runewatt/automations/traces` asks for. */
export const TRACE_PAGE = 50

export interface Problem {
  /** JSON pointer into the automation, e.g. `/actions/0/target/entity_id` ("" = the whole thing). */
  path: string
  message: string
  severity: Severity
}

export interface Editor {
  user_id: string
  user_name: string
  token_id: string
  token_name: string
  /** `web`, `rest`, `mcp`, `ws` … */
  via: string
  at: string
}

export type Block = Record<string, unknown>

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

/** What a live automation uses that the house doesn't have (any more). */
export interface Missing {
  device_triggers?: string[]
  entities?: string[]
  devices?: string[]
  areas?: string[]
  floors?: string[]
  labels?: string[]
  services?: string[]
}

export interface AutomationSummary {
  id: string
  alias: string
  description: string
  enabled: boolean
  /** Saved with automations:propose: off until someone approves it. */
  proposed: boolean
  /** Has a working (running) version. */
  live: boolean
  /** Has a newer version that isn't live. */
  pending: boolean
  mode: string
  running: number
  last_triggered: string | null
  edited: Editor
  /** Set when it needs attention: things it uses are gone. */
  missing?: Missing | null
}

export interface Status {
  id: string
  alias: string
  enabled: boolean
  mode: string
  running: number
  queued: number
  waiting: number
  last_triggered: string | null
}

export interface PendingVersion {
  config?: AutomationDoc
  edited: Editor
  /** false: someone else's work naming devices this token can't see. */
  visible: boolean
  problems?: Problem[]
}

export interface AutomationDetail {
  id: string
  config: AutomationDoc | null
  live: boolean
  pending: PendingVersion | null
  enabled: boolean
  proposed: boolean
  scopes: string[]
  created: Editor
  edited: Editor
  versions: number
  status: Status | null
  missing?: Missing | null
}

export interface SaveResult {
  id: string
  saved: boolean
  live: boolean
  pending: boolean
  message: string
  enabled: boolean
  proposed: boolean
  scopes: string[]
  problems: Problem[]
}

export interface ValidateResult {
  valid: boolean
  problems: Problem[]
  scopes?: string[]
  missing_scopes?: string[]
}

export type Outcome = 'running' | 'finished' | 'condition_failed' | 'error' | 'aborted' | 'refused'

export interface Step {
  path: string
  time: string
  kind: string
  result?: boolean
  detail?: Record<string, unknown>
  error?: string
}

export interface TriggerInfo {
  kind: string
  id?: string
  idx?: number
  description: string
  entity_id?: string
  from?: string
  to?: string
  [k: string]: unknown
}

export interface Trace {
  run_id: string
  automation_id: string
  started: string
  finished?: string
  outcome: Outcome
  dry_run: boolean
  trigger: TriggerInfo
  context_id: string
  conditions: Step[]
  steps: Step[]
  truncated: boolean
  message?: string
}

export interface TraceSummary {
  run_id: string
  started: string
  finished: string | null
  outcome: Outcome
  dry_run: boolean
  trigger: TriggerInfo
  message: string | null
  steps: number
}

/** `runewatt/automations/search_runs`: runs across automations, and with an entity, the automations that use it. */
export interface RunSearch {
  start: string
  end: string
  runs: (TraceSummary & { automation_id: string; alias: string })[]
  truncated: boolean
  entity_id?: string
  automations?: {
    id: string
    alias: string
    enabled: boolean
    /** It names the entity (in a trigger, condition or target). */
    uses: boolean
    /** How many of `runs` are its. */
    runs: number
    triggers: Record<string, unknown>[]
    /** How often each entity its triggers watch changed in the window (when history is kept). */
    trigger_changes?: Record<string, number>
  }[]
}

export interface Version {
  config: AutomationDoc
  edited: Editor
}

export interface DryRunResult {
  trace: Trace
  problems: Problem[]
  scopes: string[]
}

export interface ReplayReport {
  start: string
  end: string
  fired: number
  would_run: number
  runs: Trace[]
  truncated: boolean
  changes: number
  /** Changes it would have made itself, played into the replay (0 in older servers). */
  simulated?: number
  notes: string[]
}

export interface ReplayResult {
  report: ReplayReport
  entities: string[]
  problems: Problem[]
  scopes: string[]
}

export const HOME_MODE_ENTITY = 'select.home_mode'
export const HOME_MODES = ['home', 'away', 'night', 'guests', 'vacation'] as const
export type HomeMode = (typeof HOME_MODES)[number]
