// Turning sw.template.js into the service worker for one build (vite.config.ts runs it; docs/ui.md, "The app").
// Kept apart from the config, with nothing from Node, so the tests can run it.

/** The build's files the service worker keeps: everything it emitted but the page and source maps, in order. */
export function keptFiles(emitted: string[]): string[] {
  return emitted.filter((f) => !f.endsWith('.map') && f !== 'index.html').sort()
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

/** The service worker's source for a build that emitted `emitted`. Throws if the template lost its placeholders. */
export function serviceWorkerSource(template: string, emitted: string[]): string {
  const files = keptFiles(emitted)
  const marks = ['const FILES = __RUNEWATT_FILES__', '${__RUNEWATT_VERSION__}']
  if (!marks.every((m) => template.includes(m))) throw new Error('sw.template.js: placeholders not found')
  return template.replace(marks[0]!, `const FILES = ${JSON.stringify(files)}`).replace(marks[1]!, versionOf(files))
}
