import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, nextTick, type App } from 'vue'
import { createPinia } from 'pinia'
import AuditView from './AuditView.vue'
import { useHass } from '@/stores/hass'
import { mockAudit } from '@/tokens/mockTokens'

let app: App | null = null
afterEach(() => {
  app?.unmount()
  app = null
  document.body.innerHTML = ''
})

const settle = async () => {
  for (let i = 0; i < 4; i++) await nextTick()
}

describe('the audit log page', () => {
  it('lists changes, who made them, and what failed', async () => {
    const el = document.createElement('div')
    document.body.appendChild(el)
    app = createApp(AuditView).use(createPinia())
    const send = vi.fn(async (msg: Record<string, unknown>) => (msg.audit ? mockAudit(msg.before as string | undefined) : []))
    const hass = useHass()
    ;(hass as unknown as { conn: unknown }).conn = { sendMessagePromise: send }
    app.mount(el)
    await settle()
    expect(send).toHaveBeenCalledWith(expect.objectContaining({ type: 'runewatt/activity/list', audit: true }))
    const text = el.textContent ?? ''
    expect(text).toContain('Installed or updated plugin runewatt.hue')
    expect(text).toContain('Saved dashboard Home (sections)')
    expect(text).toContain('Runewatt was updated from 0.8.1 to 0.8.9')
    expect(text).toContain('by Runewatt itself')
    expect(text).toContain('Area not found')

    const only = el.querySelector<HTMLInputElement>('input[type=checkbox]')!
    only.checked = true
    only.dispatchEvent(new Event('change'))
    await settle()
    expect(el.querySelectorAll('[data-testid=audit-entries] li')).toHaveLength(1)
    expect(el.textContent).toContain('Deleted area attic')
  })
})
