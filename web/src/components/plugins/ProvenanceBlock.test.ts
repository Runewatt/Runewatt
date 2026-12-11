import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, type App } from 'vue'
import { createPinia } from 'pinia'
import ProvenanceBlock from './ProvenanceBlock.vue'
import type { Provenance, TrustTier } from '@/plugins/types'

vi.mock('@/components/Icon.vue', () => ({ default: { template: '<span />' } }))
let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })

function mount(tier: TrustTier, compact: boolean, overrides: Partial<Provenance> = {}) {
  const provenance: Provenance = { tier, verified: tier === 'verified', signed: tier !== 'sideloaded', digest: 'sha256:abc', source_repo: 'Runewatt/Runewatt', ...overrides }
  const el = document.createElement('div')
  document.body.appendChild(el)
  app?.unmount()
  app = createApp({ render: () => h(ProvenanceBlock, { provenance, compact }) }).use(createPinia())
  app.mount(el)
  return el
}

it('leaves the normal signed case off cards, but marks verified, community and sideloaded plugins', () => {
  expect(mount('signed', true).querySelector('.badge')).toBeNull()
  expect(mount('verified', true).querySelector('.badge.ok')).not.toBeNull()
  expect(mount('community', true).querySelector('.badge.warn')).not.toBeNull()
  expect(mount('sideloaded', true).querySelector('.badge.bad')).not.toBeNull()
  // The capability sheet still explains a signed package in full.
  expect(mount('signed', false).querySelector('.prov.ok')).not.toBeNull()
})

it.each(['Runewatt/Runewatt', 'github.com/Runewatt/Runewatt', 'https://github.com/Runewatt/Runewatt/'])(
  'links the full commit for %s and keeps build evidence in collapsed details', source_repo => {
    const commit = `486414d${'0'.repeat(33)}`
    const el = mount('verified', false, { source_repo, commit, workflow: '.github/workflows/docker.yml', transparency_log_index: 4343156769, digest: 'sha256:8f19992b0a66ffff' })
    expect(el.querySelector('.pt')?.textContent).toBe('Verified build')
    expect(el.querySelector('.source')?.textContent).toContain('Runewatt/Runewatt')
    expect(el.querySelector('.source')?.textContent).not.toContain('github.com')
    const link = el.querySelector<HTMLAnchorElement>('.source a')!
    expect(link.textContent).toBe('486414d')
    expect(link.href).toBe(`https://github.com/Runewatt/Runewatt/commit/${commit}`)
    expect(link.rel).toContain('noopener')
    const details = el.querySelector('details')!
    expect(details.open).toBe(false)
    expect(details.querySelector('summary')?.textContent).toBe('Build details')
    expect(details.textContent).toContain('.github/workflows/docker.yml')
    expect(details.textContent).toContain('4,343,156,769')
    expect(details.textContent).toContain('8f19992b0a66')
    expect(details.querySelector('a')?.href).toBe(link.href)
  },
)

it('links repository builds to the selected GitHub repository without upgrading their trust label', () => {
  const el = mount('repo', false, { source_repo: 'another/source', github_repo: 'github.com/example/plugin', commit: '486414d' })
  expect(el.querySelector('.pt')?.textContent).toBe('Built on GitHub')
  expect(el.querySelector<HTMLAnchorElement>('.source a')?.href).toBe('https://github.com/example/plugin/commit/486414d')
})

it.each([
  { source_repo: 'https://github.com.evil.test/Runewatt/Runewatt', commit: '486414d' },
  { source_repo: 'javascript:alert(1)', commit: '486414d' },
  { source_repo: 'Runewatt/..', commit: '486414d' },
  { commit: '../settings' },
  { source_repo: undefined, claimed_repo: 'github.com/untrusted/claim', commit: '486414d' },
  { commit: undefined },
])('does not invent a commit destination from invalid or missing provenance: %j', overrides => {
  expect(mount('verified', false, overrides).querySelector('a')).toBeNull()
})
