// `runewatt/settings/*` for the demo house. The settings themselves are the server's real ones
// (demo-settings.json is written by a test in crates/runewatt-server/src/settings.rs).

import type { HassConfig } from '@/ha/types'
import demo from './demo-settings.json'
import { formatCoordinates, parseCoordinates } from './coordinates'
import { parse, sameValue, type Setting, type SettingValue, type SettingsView } from './model'

const base = demo as unknown as SettingsView

export class SettingsError extends Error {
  readonly code = 'invalid_format'
  /** As the server sends it: `srv.err.<key>` and its placeholders. */
  constructor(message: string, readonly translation?: { key: string; placeholders?: Record<string, string | number> }) {
    super(message)
  }
}

export class SettingsMock {
  private saved: Record<string, SettingValue> = {}
  private boot: Record<string, SettingValue>

  constructor(private config: HassConfig) {
    // The demo house's own name, place and units.
    const c = config
    this.saved = {
      location_name: c.location_name,
      ...(c.latitude !== undefined && c.longitude !== undefined && { coordinates: formatCoordinates(c.latitude, c.longitude) }),
      ...(c.elevation !== undefined && { elevation: c.elevation }),
      time_zone: c.time_zone,
      ...(c.currency && { currency: c.currency }),
      ...(c.language && { language: c.language }),
      country: 'CA',
    }
    this.boot = Object.fromEntries(base.settings.map((s) => [s.key, this.value(s)]))
  }

  private value(s: Setting): SettingValue {
    return this.saved[s.key] ?? s.default
  }

  view(): SettingsView {
    // Secrets are never read back, as on the server.
    const settings = base.settings.map((s) => ({ ...s, value: s.kind.type === 'secret' ? '' : this.value(s), saved: s.key in this.saved }))
    return {
      ...base,
      settings,
      restart_pending: settings.filter((s) => s.applies === 'restart' && !sameValue(s.value, this.boot[s.key] ?? s.default)).map((s) => s.key),
    }
  }

  apply() {
    this.boot = Object.fromEntries(base.settings.map((s) => [s.key, this.value(s)]))
    return { applying: true }
  }

  update(changes: Record<string, unknown>): SettingsView {
    const next = { ...this.saved }
    for (const [k, v] of Object.entries(changes)) {
      const s = base.settings.find((x) => x.key === k)
      if (!s) throw new SettingsError(`unknown setting "${k}"`, { key: 'srv.err.unknown', placeholders: { key: `"${k}"` } })
      if (v === null) {
        delete next[k]
        continue
      }
      const raw = Array.isArray(v) ? v.join('\n') : typeof v === 'boolean' ? v : String(v)
      const r = parse(raw, s.kind)
      if (!r.ok) throw new SettingsError(`${s.label}: ${r.error}`)
      if (s.kind.type === 'secret' && r.value === '') delete next[k]
      else next[k] = r.value
    }
    const n = (k: string) => Number(next[k] ?? base.settings.find((s) => s.key === k)?.default)
    if (n('restart_max_s') < n('restart_base_s')) throw new SettingsError("Longest wait between restarts can't be shorter than the first restart", { key: 'srv.err.restart_wait' })
    if (n('max_state_global_mb') < n('max_state_mb')) throw new SettingsError("State memory for all plugins can't be less than for one plugin", { key: 'srv.err.state_memory' })
    this.saved = next
    this.applyHome()
    return this.view()
  }

  /** `runewatt/updates/status`: the demo always runs the newest release. */
  updates(running: string, checkedAt: number) {
    const mode = String(this.saved.server_updates ?? base.settings.find((s) => s.key === 'server_updates')?.default ?? 'off')
    const hour = Number(this.saved.server_update_hour ?? base.settings.find((s) => s.key === 'server_update_hour')?.default ?? 4)
    return { running, supported: true, mode, hour, newest: running, newer: false, downloaded: null, download_failed: null, checked_at: checkedAt, problem: null }
  }

  /** `runewatt/ha_bridge/status`: the demo house has no Home Assistant to reach. */
  bridgeStatus() {
    const on = this.saved.ha_bridge === true
    const url = String(this.saved.ha_url ?? '')
    const token = 'ha_token' in this.saved
    const error = !on ? null : !url ? 'Add Home Assistant’s address.' : !token ? 'Add an access token.' : 'the demo house can’t reach Home Assistant; connect to a real Runewatt server to use the bridge'
    return {
      state: on ? 'error' : 'off',
      enabled: on,
      url,
      ha_version: null,
      location_name: null,
      entities: 0,
      actions: 0,
      error,
      since: new Date().toISOString(),
      retry_at: on && url && token ? new Date(Date.now() + 60_000).toISOString() : null,
    }
  }

  private applyHome() {
    const get = (k: string) => this.value(base.settings.find((s) => s.key === k)!)
    const us = get('unit_system') === 'us_customary'
    const where = parseCoordinates(String(get('coordinates')))
    Object.assign(this.config, {
      location_name: String(get('location_name')),
      ...(where && { latitude: where[0], longitude: where[1] }),
      elevation: Number(get('elevation')),
      time_zone: String(get('time_zone')),
      currency: String(get('currency')),
      language: String(get('language')),
      unit_system: us
        ? { temperature: '°F', length: 'mi', mass: 'lb', volume: 'gal', pressure: 'psi', wind_speed: 'mph', accumulated_precipitation: 'in' }
        : { temperature: '°C', length: 'km', mass: 'kg', volume: 'L', pressure: 'hPa', wind_speed: 'km/h', accumulated_precipitation: 'mm' },
    })
  }
}
