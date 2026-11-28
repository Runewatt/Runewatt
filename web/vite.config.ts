import { defineConfig } from 'vitest/config'
import vue from '@vitejs/plugin-vue'
import { fileURLToPath, URL } from 'node:url'

// The Runewatt server serves this bundle at "/" and the HA-compatible API at /api.
// In dev, proxy the API to a locally running runewatt-server (default :9288).
const backend = process.env.RUNEWATT_BACKEND ?? 'http://127.0.0.1:9288'
// The demo site on GitHub Pages lives under the repository's path (.github/workflows/pages.yml).
const base = process.env.RUNEWATT_BASE ?? '/'

export default defineConfig({
  base,
  plugins: [vue()],
  resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
  server: {
    proxy: {
      '/api/websocket': { target: backend, ws: true, changeOrigin: true },
      '/api': { target: backend, changeOrigin: true },
    },
  },
  build: { outDir: 'dist', sourcemap: true, target: 'es2022' },
  test: { environment: 'jsdom', include: ['src/**/*.test.ts'] },
})
