import { defineConfig } from 'vitest/config'
import { searchForWorkspaceRoot, type Plugin } from 'vite'
import vue from '@vitejs/plugin-vue'
import { readFileSync } from 'node:fs'
import { fileURLToPath, URL } from 'node:url'
import { serviceWorkerSource } from './src/sw-build'

// The Runewatt server serves this bundle at "/" and the HA-compatible API at /api.
// In dev, proxy the API to a locally running runewatt-server (default :9288).
const backend = process.env.RUNEWATT_BACKEND ?? 'http://127.0.0.1:9288'
// The demo site on GitHub Pages lives under the repository's path (.github/workflows/pages.yml).
const base = process.env.RUNEWATT_BASE ?? '/'
const appVersion = readFileSync(new URL('../Cargo.toml', import.meta.url), 'utf8').match(/\[workspace\.package\][\s\S]*?version\s*=\s*"([^"]+)"/)![1]

/** The service worker (sw.template.js), with this build's files in it: sw.js at the app's root. */
function serviceWorker(): Plugin {
  return {
    name: 'runewatt-service-worker',
    apply: 'build',
    generateBundle(_, bundle) {
      const template = readFileSync(new URL('./sw.template.js', import.meta.url), 'utf8')
      this.emitFile({ type: 'asset', fileName: 'sw.js', source: serviceWorkerSource(template, Object.keys(bundle)) })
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
  plugins: [vue(), serviceWorker()],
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
