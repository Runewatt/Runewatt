// What `runewatt/scenes/*` takes and sends back. The replies are written from the server's own
// types (`crates/runewatt-server/src/web_types.rs`); the documents are described here.

export type { DocSaveResult as SceneSaveResult, DocValidateResult as SceneValidateResult, SceneCapture, SceneSummary } from '@/generated/automation-replies'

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
