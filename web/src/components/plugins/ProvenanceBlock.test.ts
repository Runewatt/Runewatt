import { afterEach, expect, it, vi } from 'vitest'
import { createApp, h, type App } from 'vue'
import ProvenanceBlock from './ProvenanceBlock.vue'
import type { Provenance, TrustTier } from '@/plugins/types'

vi.mock('@/components/Icon.vue', () => ({ default: { template: '<span />' } }))
let app: App | undefined
afterEach(() => { app?.unmount(); document.body.innerHTML = '' })

function mount(tier: TrustTier, compact: boolean) {
  const provenance: Provenance = { tier, verified: tier === 'verified', signed: tier !== 'sideloaded', digest: 'sha256:abc', source_repo: 'Runewatt/Runewatt' }
  const el = document.createElement('div')
  document.body.appendChild(el)
  app?.unmount()
  app = createApp({ render: () => h(ProvenanceBlock, { provenance, compact }) })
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
