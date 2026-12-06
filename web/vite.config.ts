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

export default defineConfig({
  base,
  define: { 'import.meta.env.VITE_RUNEWATT_VERSION': JSON.stringify(appVersion) },
  plugins: [vue(), serviceWorker()],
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
