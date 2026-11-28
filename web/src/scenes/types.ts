// The shapes `runewatt/scenes/*` sends back (see crates/runewatt-server/src/scenes.rs).

import type { Editor, Problem } from '@/automations/types'

/** How a scene wants one entity: its state (`"off"`), or its state with attributes. */
export type SceneTarget = string | number | boolean | Record<string, unknown>

/** A scene in Home Assistant's syntax. */
export interface SceneDoc {
  id?: string
  name?: string
  icon?: string
  entities?: Record<string, SceneTarget>
  metadata?: Record<string, unknown>
  [k: string]: unknown
}

export interface SceneSummary {
  id: string
  entity_id: string
  config: SceneDoc
  /** When it was last turned on (since the server started), or null. */
  last_activated: string | null
  scopes: string[]
  created: Editor
  edited: Editor
}

export interface SceneSaveResult {
  id: string
  saved: boolean
  scopes: string[]
  problems: Problem[]
}

export interface SceneValidateResult {
  valid: boolean
  problems: Problem[]
  scopes: string[] | null
}
