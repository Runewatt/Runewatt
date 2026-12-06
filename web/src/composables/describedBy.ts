/**
 * A field's `aria-describedby`: the ids of the help and error messages shown with it, so a screen reader reads the
 * error when the field takes focus. Ids for messages not shown (false, null, undefined) are left out; with none, no
 * attribute at all.
 */
export function describedBy(...ids: (string | false | null | undefined)[]): string | undefined {
  return ids.filter((id): id is string => !!id).join(' ') || undefined
}

/** A stable id-safe form of a field key (`data.entity_id` → `data_entity_id`). */
export const idPart = (key: string) => key.replace(/[^\w-]/g, '_')
