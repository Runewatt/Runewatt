// What `runewatt/scripts/*` takes and sends back. The replies are written from the server's own
// types (`crates/runewatt-server/src/web_types.rs`); the documents are described here.

import type { Block } from '@/automations/types'

export type { DocSaveResult as ScriptSaveResult, DocValidateResult as ScriptValidateResult, ScriptSummary } from '@/generated/automation-replies'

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
