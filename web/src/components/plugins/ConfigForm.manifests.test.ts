// Every bundled plugin's settings form, built from its real manifest: it renders without Vue
// warnings, each list of entries can take a new entry with its fields, an entry field's choices
// show their labels, and a setting kept only for older saved settings shows only while it holds
// something.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import ConfigForm from './ConfigForm.vue'
import type { JsonSchema } from '@/plugins/types'

vi.mock('@/components/NewPip.vue', () => ({ default: { render: () => null } }))

interface Manifest { id: string; config_schema?: JsonSchema }
const manifests = Object.values(
  import.meta.glob<Manifest>('../../../../plugins/*/pkg/runewatt-plugin.json', { eager: true, import: 'default' }),
).filter((m) => m.config_schema?.properties)

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
  vi.restoreAllMocks()
})

function mount(schema: JsonSchema, value: Record<string, unknown> = {}) {
  const el = document.createElement('div')
  document.body.appendChild(el)
  app = createApp(ConfigForm, { schema, value, onSave: () => {} })
  app.mount(el)
  return el
}

type Props = Record<string, JsonSchema & { deprecated?: boolean; 'x-enum-labels'?: Record<string, string> }>

describe('settings forms of the bundled plugins', () => {
  it('finds the bundled manifests', () => {
    expect(manifests.length).toBeGreaterThan(50)
  })

  it.each(manifests.map((m) => [m.id, m] as const))('%s', async (_, m) => {
    const warn = vi.spyOn(console, 'warn')
    const schema = m.config_schema!
    const props = schema.properties as Props
    const el = mount(schema)
    await nextTick()
    expect(el.querySelector('form')).not.toBeNull()

    for (const [key, p] of Object.entries(props)) {
      const shown = el.querySelector(`[data-testid="cfg-${key}"]`) !== null
      // Older settings stay out of the way until they hold something.
      if (p.deprecated) expect(shown, `${key} is shown while empty`).toBe(false)
      if (p.type !== 'array' || p.items?.type !== 'object' || p.deprecated) continue
      const add = el.querySelector<HTMLButtonElement>(`[data-testid="cfg-${key}-add"]`)
      expect(add, `${key} has Add`).not.toBeNull()
      add!.click()
      await nextTick()
      const entry = el.querySelector(`[data-testid="cfg-${key}-0"]`)
      expect(entry, `${key} takes an entry`).not.toBeNull()
      for (const [field, f] of Object.entries((p.items!.properties ?? {}) as Props)) {
        const labels = f['x-enum-labels']
        if (!labels) continue
        const options = [...entry!.querySelectorAll('option')].map((o) => o.textContent)
        for (const label of Object.values(labels)) expect(options, `${key}.${field}`).toContain(label)
      }
    }
    expect(warn.mock.calls.filter((c) => String(c[0]).includes('[Vue warn]'))).toEqual([])
  })

  it('shows an older setting while it holds something', async () => {
    const m = manifests.find((x) => x.id === 'runewatt.esphome')!
    const el = mount(m.config_schema!, { encryption_keys: ['ratgdov25i-1a2b3c=abc='] })
    await nextTick()
    expect(el.querySelector('[data-testid="cfg-encryption_keys"]')).not.toBeNull()
  })
})
