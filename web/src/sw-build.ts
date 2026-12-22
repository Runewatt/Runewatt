// Turning sw.template.js into the service worker for one build (vite.config.ts runs it; docs/ui.md, "The app").
// Kept apart from the config, with nothing from Node, so the tests can run it.

/** The build's files the service worker keeps: everything it emitted but the page and source maps, in order. */
export function keptFiles(emitted: string[]): string[] {
  return emitted.filter((f) => !f.endsWith('.map') && f !== 'index.html').sort()
}

/** What the build step needs to know of one emitted file (Rollup's bundle entry, cut down). */
export interface Emitted {
  type: 'chunk' | 'asset'
  isEntry?: boolean
  facadeModuleId?: string | null
  imports?: string[]
  dynamicImports?: string[]
  viteMetadata?: { importedCss?: Set<string>; importedAssets?: Set<string> }
  source?: string | Uint8Array
}

/**
 * Modules loaded only when someone asks for them: other languages, the demo's pretend home, the
 * full icon catalogs, the license list and the map picker. What they alone bring in is kept the
 * first time it's used, not when the app is installed.
 */
export const ON_FIRST_USE: RegExp[] = [
  /\/src\/i18n\/locales\/[^/]+\.json$/,
  /\/runewatt-pkg\/locales\/common\/[^/]+\.json$/,
  /\/src\/ha\/mock\.ts$/,
  /\/src\/icons\/(mdi|si|lucide)\.json\?raw$/,
  /\/src\/generated\/licenses\.json$/,
  /\/src\/components\/settings\/LocationPicker\.vue$/,
  /\/src\/dashboards\/plan3d\/Plan3d\.vue$/,
]

/** Fonts and pictures: a theme's, or a script's or language's, so most installs never draw them. */
const MEDIA = /\.(woff2?|ttf|otf|jpe?g|png|webp|avif|gif)$/

/**
 * The files kept only once they're first used, of a build's `bundle`: everything the entry
 * can't reach without one of the `ON_FIRST_USE` modules, and fonts and pictures the page
 * doesn't preload. The rest is what the app needs to open with no connection.
 */
export function firstUseFiles(bundle: Record<string, Emitted>, later: RegExp[] = ON_FIRST_USE): string[] {
  const rare = (id: string | null | undefined) => !!id && later.some((r) => r.test(id.replace(/\\/g, '/')))
  const reached = new Set<string>()
  const assets = new Set<string>()
  const walk = (name: string) => {
    const c = bundle[name]
    if (!c || c.type !== 'chunk' || reached.has(name)) return
    reached.add(name)
    for (const f of c.viteMetadata?.importedCss ?? []) assets.add(f)
    for (const f of c.viteMetadata?.importedAssets ?? []) assets.add(f)
    for (const i of c.imports ?? []) walk(i)
    for (const i of c.dynamicImports ?? []) if (!rare(bundle[i]?.facadeModuleId)) walk(i)
  }
  for (const [name, c] of Object.entries(bundle)) if (c.type === 'chunk' && c.isEntry) walk(name)
  const page = bundle['index.html']?.source
  const named = (f: string) => (typeof page === 'string' ? page : new TextDecoder().decode(page ?? new Uint8Array())).includes(f)
  return keptFiles(Object.keys(bundle)).filter((f) => {
    const c = bundle[f]!
    if (c.type === 'chunk') return !reached.has(f)
    if (MEDIA.test(f)) return !named(f)
    return f.endsWith('.css') && !assets.has(f) && !named(f)
  })
}

/** A short name for a list of files, changing whenever any of them does (their names carry their hashes). */
export function versionOf(files: string[]): string {
  // cyrb53: not for secrets, only to tell builds apart.
  const text = files.join('\n')
  let h1 = 0xdeadbeef
  let h2 = 0x41c6ce57
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i)
    h1 = Math.imul(h1 ^ c, 2654435761)
    h2 = Math.imul(h2 ^ c, 1597334677)
  }
  h1 = Math.imul(h1 ^ (h1 >>> 16), 2246822507) ^ Math.imul(h2 ^ (h2 >>> 13), 3266489909)
  h2 = Math.imul(h2 ^ (h2 >>> 16), 2246822507) ^ Math.imul(h1 ^ (h1 >>> 13), 3266489909)
  return ((h2 >>> 0).toString(16).padStart(8, '0') + (h1 >>> 0).toString(16).padStart(8, '0')).slice(0, 12)
}

/**
 * The service worker's source for a build that emitted `emitted`, keeping `later` (of those) only
 * once they're first used. Throws if the template lost its placeholders.
 */
export function serviceWorkerSource(template: string, emitted: string[], later: string[] = []): string {
  const all = keptFiles(emitted)
  const onUse = new Set(later)
  const files = all.filter((f) => !onUse.has(f))
  const marks = ['const FILES = __RUNEWATT_FILES__', 'const LATER = __RUNEWATT_LATER__', '${__RUNEWATT_VERSION__}']
  if (!marks.every((m) => template.includes(m))) throw new Error('sw.template.js: placeholders not found')
  return template
    .replace(marks[0]!, `const FILES = ${JSON.stringify(files)}`)
    .replace(marks[1]!, `const LATER = ${JSON.stringify(all.filter((f) => onUse.has(f)))}`)
    .replace(marks[2]!, versionOf(all))
}
