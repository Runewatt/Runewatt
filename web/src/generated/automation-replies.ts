// Written by crates/runewatt-server/src/web_types.rs from the types the server sends. Don't edit:
// change the type in Rust and run `cargo test -p runewatt-server web_types`.

import type { AutomationDoc, Block } from '@/automations/types'
import type { SceneDoc, SceneTarget } from '@/scenes/types'
import type { ScriptDoc } from '@/scripts/types'

export type Severity = "error" | "warning"

/** Something wrong (or worth a look) in an automation, at a JSON pointer into its document. */
export type Problem = {
  /** JSON pointer, e.g. `/actions/0/target/entity_id`. */
  path: string
  message: string
  severity: Severity
}

/**
 * What a saved automation names that the house doesn't have (any more): entities, devices,
 * areas, floors, labels and actions. A live automation with any of these is shown as needing
 * attention.
 */
export type Missing = {
  device_triggers?: Array<string>
  entities?: Array<string>
  devices?: Array<string>
  areas?: Array<string>
  floors?: Array<string>
  labels?: Array<string>
  services?: Array<string>
}

export type Status = {
  id: string
  alias: string
  enabled: boolean
  mode: string
  running: number
  queued: number
  /** `for` timers waiting to run out. */
  waiting: number
  last_triggered: string | null
}

/** How a run ended. */
export type Outcome = "running" | "finished" | "condition_failed" | "error" | "aborted" | "refused"

/** What started a run. */
export type TriggerInfo = {
  /** Index into `triggers` (`None` when started by hand). */
  index: number | null
  /** The trigger's `id` (or its index as a string). */
  id: string | null
  /** `state`, `numeric_state`, `time`, `time_pattern`, `sun`, `event` or `manual`. */
  kind: string
  description: string
  entity_id?: string
  from?: string
  to?: string
  event_type?: string
}

/** One thing a run did, or a condition it checked. */
export type Step = {
  /** JSON pointer into the automation, e.g. `/actions/2/choose/0/sequence/1`. */
  path: string
  time: string
  /** `condition`, `call`, `delay`, `wait`, `event`, `choose`, `if`, `repeat`, `stop`, `skipped`, … */
  kind: string
  /** For a condition: whether it passed. */
  result?: boolean
  /** What the step saw or did (states read, targets resolved, which branch ran, …). */
  detail?: Record<string, unknown>
  error?: string
}

/** One run, step by step. */
export type Trace = {
  run_id: string
  automation_id: string
  started: string
  finished?: string
  outcome: Outcome
  /** A dry run: nothing was called, fired or waited for. */
  dry_run: boolean
  /** What started it: `{"kind": "state", "id": "0", "description": "…", "entity_id": …, "from": …, "to": …}`. */
  trigger: TriggerInfo
  /** The context every change in this run carries (look it up in the activity log). */
  context_id: string
  conditions: Array<Step>
  steps: Array<Step>
  truncated: boolean
  /** Why it stopped early (a `stop` reason, the failed condition, the error). */
  message?: string
  /** What `set_conversation_response` last set: the conversation agent's answer. */
  conversation_response?: string
}

/** A run as lists show it: no steps, only how many there are. */
export type TraceSummary = {
  run_id: string
  started: string
  finished: string | null
  outcome: Outcome
  dry_run: boolean
  trigger: TriggerInfo
  message: string | null
  steps: number
}

/** What a replay found. */
export type ReplayReport = {
  start: string
  end: string
  /** Times a trigger would have fired. */
  fired: number
  /** Of those, runs whose conditions passed. */
  would_run: number
  /** One dry run per fire, oldest first; `started` is when it would have happened. */
  runs: Array<Trace>
  /** More fires than [`MAX_REPLAY_RUNS`]; the rest are counted but not shown. */
  truncated: boolean
  /** Recorded state changes walked through. */
  changes: number
  /** Its own effects that were simulated (changes it would have made). */
  simulated: number
  /** Why some triggers couldn't be replayed. */
  notes: Array<string>
}

/** Who saved something, and when. */
export type Editor = {
  user_id: string
  user_name: string
  token_id: string
  token_name: string
  /** `web`, `rest`, `mcp`, `ws` … */
  via: string
  at: string
}

/** An automation as the list shows it. */
export type AutomationSummary = {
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
  /** Runs going on now. */
  running: number
  last_triggered: string | null
  edited: Editor
  /** Set when it needs attention: things it uses are gone. */
  missing: Missing | null
}

/** A saved version that isn't live. */
export type PendingVersion = {
  config?: AutomationDoc
  edited: Editor
  /** false: someone else's work naming devices this token can't see (no config or problems). */
  visible: boolean
  problems?: Array<Problem>
}

/** One automation with its document, state and permissions. */
export type AutomationDetail = {
  id: string
  /** The live version; null while there's only a pending one. */
  config: AutomationDoc | null
  live: boolean
  pending: PendingVersion | null
  enabled: boolean
  proposed: boolean
  /** What the live version may do. */
  scopes: Array<string>
  created: Editor
  edited: Editor
  /** How many earlier versions are kept. */
  versions: number
  status: Status | null
  missing: Missing | null
}

/** An earlier version, as saved. */
export type Version = {
  config: AutomationDoc
  edited: Editor
}

export type SaveResult = {
  id: string
  saved: boolean
  /** This version is live now. */
  live: boolean
  /** It was kept as the pending version instead. */
  pending: boolean
  /** What happened, in words. */
  message: string
  enabled: boolean
  proposed: boolean
  scopes: Array<string>
  problems: Array<Problem>
}

export type ValidateResult = {
  valid: boolean
  problems: Array<Problem>
  /** What it needs, when it's valid. */
  scopes?: Array<string>
  /** Which of those this token doesn't have. */
  missing_scopes?: Array<string>
}

export type DiscardResult = {
  id: string
  discarded: boolean
  /** Nothing of it was live, so the automation went too. */
  deleted: boolean
}

export type EnableResult = {
  id: string
  enabled: boolean
}

export type TriggerResult = {
  id: string
  run_id: string
}

export type DryRunResult = {
  trace: Trace
  problems: Array<Problem>
  scopes: Array<string>
}

export type ReplayResult = {
  report: ReplayReport
  /** The entities whose history it read. */
  entities: Array<string>
  problems: Array<Problem>
  scopes: Array<string>
}

/** `runewatt/automations/search_runs`: runs across automations, and with an entity, the automations that use it. */
export type RunSearch = {
  start: string
  end: string
  /** Newest first. */
  runs: (TraceSummary & {
    automation_id: string
    alias: string
  })[]
  truncated: boolean
  /** The entity asked about. */
  entity_id?: string
  /** With an entity: every automation that uses it, whether it ran or not. */
  automations?: Array<EntityUse>
}

/** An automation that uses the entity a search is about. */
export type EntityUse = {
  id: string
  alias: string
  enabled: boolean
  /** It names the entity (in a trigger, condition or target). */
  uses: boolean
  /** How many of `runs` are its. */
  runs: number
  triggers: Block[]
  /** How often each entity its triggers watch changed in the window (when history is kept). */
  trigger_changes?: { [key in string]: number }
}

export type ScriptSummary = {
  id: string
  entity_id: string
  config: ScriptDoc
  running: boolean
  last_triggered: string | null
  scopes: Array<string>
  created: Editor
  edited: Editor
}

export type SceneSummary = {
  id: string
  entity_id: string
  config: SceneDoc
  /** When it was last turned on (since the server started), or null. */
  last_activated: string | null
  scopes: Array<string>
  created: Editor
  edited: Editor
}

/** Entities as they are now, written as a scene's `entities`. */
export type SceneCapture = {
  entities: Record<string, SceneTarget>
}

/** A script or scene saved (one with errors isn't). */
export type DocSaveResult = {
  id: string
  saved: boolean
  scopes: Array<string>
  problems: Array<Problem>
}

/** A script or scene checked without saving it. */
export type DocValidateResult = {
  valid: boolean
  problems: Array<Problem>
  /** What it needs; null when it isn't valid. */
  scopes: Array<string> | null
}

/** A recently deleted automation, script or scene. */
export type TrashedItem = {
  id: string
  name: string
  /** Who deleted it, and when. */
  deleted: Editor
  /** When it's dropped for good. */
  expires: string
  /** Automations: whether it was on. */
  enabled?: boolean
  /** Automations: how many earlier versions it has. */
  versions?: number
}
