import aliases from '../../../plugins/id-migrations.json'

/** Exact shipped-package aliases; third-party plugin namespaces remain independent. */
export function officialPluginId(id: string): string {
  return Object.hasOwn(aliases, id) ? (aliases as Record<string, string>)[id]! : id
}

export function officialThemeRef(ref: string): string {
  if (!ref.startsWith('pack:')) return ref
  const slash = ref.indexOf('/')
  if (slash < 0) return ref
  return `pack:${officialPluginId(ref.slice(5, slash))}${ref.slice(slash)}`
}
