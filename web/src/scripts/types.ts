// The shapes `runewatt/scripts/*` sends back (see crates/runewatt-server/src/scripts.rs).

import type { Block, Editor, Problem } from '@/automations/types'

/** One thing a script takes when it starts, as Home Assistant describes it. */
export interface ScriptField {
  name?: string
  description?: string
  required?: boolean
  default?: unknown
  example?: unknown
  selector?: Record<string, unknown>
}

/** A script in Home Assistant's syntax. */
export interface ScriptDoc {
  id?: string
  alias?: string
  description?: string
  icon?: string
  mode?: string
  max?: number
  fields?: Record<string, ScriptField>
  variables?: Record<string, unknown>
  sequence?: Block[] | Block
  [k: string]: unknown
}

export interface ScriptSummary {
  id: string
  entity_id: string
  config: ScriptDoc
  running: boolean
  last_triggered: string | null
  scopes: string[]
  created: Editor
  edited: Editor
}

export interface ScriptSaveResult {
  id: string
  saved: boolean
  scopes: string[]
  problems: Problem[]
}

export interface ScriptValidateResult {
  valid: boolean
  problems: Problem[]
  scopes: string[] | null
}
