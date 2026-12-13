import { defineConfig } from 'vitest/config'
import { searchForWorkspaceRoot, type Plugin } from 'vite'
import vue from '@vitejs/plugin-vue'
import { readFileSync } from 'node:fs'
import { readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { brotliCompress, constants as zlib, gzip } from 'node:zlib'
import { fileURLToPath, URL } from 'node:url'
import { firstUseFiles, serviceWorkerSource, type Emitted } from './src/sw-build'

// The Runewatt server serves this bundle at "/" and the HA-compatible API at /api.
// In dev, proxy the API to a locally running runewatt-server (default :9288).
const backend = process.env.RUNEWATT_BACKEND ?? 'http://127.0.0.1:9288'
// The demo site on GitHub Pages lives under the repository's path (.github/workflows/pages.yml).
const base = process.env.RUNEWATT_BASE ?? '/'
const appVersion = readFileSync(new URL('../Cargo.toml', import.meta.url), 'utf8').match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/)![1]

/**
 * The service worker (sw.template.js), with this build's files in it: sw.js at the app's root.
 * It keeps at install what the app needs to open with no connection, and the rest on first use
 * (src/sw-build.ts, `firstUseFiles`).
 */
function serviceWorker(): Plugin {
  return {
    name: 'runewatt-service-worker',
    apply: 'build',
    // After the page is written, so the fonts it preloads are kept at install.
    generateBundle: { order: 'post', handler(_, bundle) {
      const template = readFileSync(new URL('./sw.template.js', import.meta.url), 'utf8')
      const later = firstUseFiles(bundle as unknown as Record<string, Emitted>)
      this.emitFile({ type: 'asset', fileName: 'sw.js', source: serviceWorkerSource(template, Object.keys(bundle), later) })
    } },
  }
}

const brotli = promisify(brotliCompress)
const gzipped = promisify(gzip)

/**
 * Brotli and gzip copies of the app's scripts, styles and page next to each file (app.js.br,
 * app.js.gz). The server sends whichever one a browser accepts, so a phone or the service worker
 * fetching the app downloads a fraction of it, and the server never compresses per request.
 * A copy is kept only where it's clearly smaller; the service worker's list doesn't name them.
 */
function precompress(): Plugin {
  const compressible = /\.(js|mjs|css|html|svg|json|webmanifest)$/
  return {
    name: 'runewatt-precompress',
    apply: 'build',
    async writeBundle(options, bundle) {
      const dir = options.dir!
      const files = Object.keys(bundle).filter((f) => compressible.test(f))
      await Promise.all(
        files.map(async (f) => {
          const raw = await readFile(join(dir, f))
          if (raw.length < 1024) return
          const [br, gz] = await Promise.all([
            brotli(raw, { params: { [zlib.BROTLI_PARAM_QUALITY]: zlib.BROTLI_MAX_QUALITY, [zlib.BROTLI_PARAM_SIZE_HINT]: raw.length } }),
            gzipped(raw, { level: 9 }),
          ])
          if (br.length < raw.length * 0.9) await writeFile(join(dir, `${f}.br`), br)
          if (gz.length < raw.length * 0.9) await writeFile(join(dir, `${f}.gz`), gz)
        }),
      )
    },
  }
}

/**
 * A theme's corner shape (themes/apply.ts `--corner-shape`) applies to every corner drawn with the
 * theme's radii (`var(--radius-s|m|l)`), and nowhere else: pills and circles stay round, and focus
 * rings keep the shape of what they surround. Added at build time so no component has to opt in.
 */
function cornerShapes() {
  return {
    postcssPlugin: 'runewatt-corner-shapes',
    Declaration: {
      'border-radius': (decl: { value: string; parent?: { selector?: string; some: (fn: (n: { type: string; prop?: string }) => boolean) => boolean }; cloneAfter: (o: object) => unknown }) => {
        const rule = decl.parent
        if (!/var\(--radius-[sml]\b/.test(decl.value) || !rule || /:focus/.test(rule.selector ?? '')) return
        if (rule.some((n) => n.type === 'decl' && n.prop === 'corner-shape')) return
        decl.cloneAfter({ prop: 'corner-shape', value: 'var(--corner-shape, round)' })
      },
    },
  }
}

export default defineConfig({
  base,
  define: { 'import.meta.env.VITE_RUNEWATT_VERSION': JSON.stringify(appVersion) },
  plugins: [vue(), serviceWorker(), precompress()],
  css: { postcss: { plugins: [cornerShapes()] } },
  resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
  server: {
    // The plugin common dictionary is outside web/; the app reads its state words from it.
    fs: { allow: [searchForWorkspaceRoot(process.cwd()), '../crates/runewatt-pkg/locales/common', '../plugins', '../sdk/ui'] },
    proxy: {
      '/api/websocket': { target: backend, ws: true, changeOrigin: true },
      '/api': { target: backend, changeOrigin: true },
      '/auth': { target: backend, changeOrigin: true },
    },
  },
  build: { outDir: 'dist', sourcemap: true, target: 'es2022' },
  test: { environment: 'jsdom', include: ['src/**/*.test.ts'] },
})
