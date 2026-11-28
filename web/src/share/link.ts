// Share links: a `kind: share` token holding 1-16 `dashboard:<id>[:control]` scopes, opened at
// `/share#k=<token>` (and each dashboard at `/share/<id>`). The token stays in the URL fragment, so browsers never send it to the
// server or to proxies; the page reads it, stores it and removes it from the address bar.

export interface ShareCall {
  service: string
  entity_id: string
  pin: boolean
}

/** What `runewatt/share/info` returns for a share link. */
export interface ShareInfo {
  /** In the order the link lists them; the first opens at `/share`. */
  dashboards: { id: string; control: boolean }[]
  /** Any of them has "controls work". */
  control: boolean
  pin: boolean
  calls: ShareCall[]
  name: string
  expires_at: string | null
}

export type ShareVerdict = 'ok' | 'pin' | 'no'

export function shareScope(dashboardId: string, control: boolean): string {
  return `dashboard:${dashboardId}${control ? ':control' : ''}`
}

/** The most dashboards one link can open (the server's `MAX_SHARED_DASHBOARDS`). */
export const MAX_SHARED_DASHBOARDS = 16

/** The dashboards a share token's scopes open. */
export function sharedDashboards(scopes: string[]): { dashboardId: string; control: boolean }[] {
  return scopes.map(parseShareScope).filter((x): x is { dashboardId: string; control: boolean } => !!x)
}

/** Where a shared dashboard opens. */
export function sharePath(info: ShareInfo | null, id: string): string {
  return info?.dashboards[0]?.id === id ? '/share' : `/share/${id}`
}

export function parseShareScope(scope: string | undefined): { dashboardId: string; control: boolean } | null {
  const m = /^dashboard:([a-z0-9_-]+)(:control)?$/.exec(scope ?? '')
  return m ? { dashboardId: m[1]!, control: !!m[2] } : null
}

/**
 * The link to hand out. `server` is only added when the Runewatt server isn't where this page is
 * served from (a dev setup); normally the page and the server share an origin.
 */
export function buildShareUrl(pageOrigin: string, token: string, server?: string | null): string {
  const base = pageOrigin.replace(/\/+$/, '')
  let hash = `k=${encodeURIComponent(token)}`
  const s = server?.replace(/\/+$/, '')
  if (s && s !== base) hash += `&s=${encodeURIComponent(s)}`
  return `${base}/share#${hash}`
}

/** Read a share link's fragment (`#k=…[&s=…]`). */
export function readShareHash(hash: string): { token: string; server: string | null } | null {
  const p = new URLSearchParams(hash.replace(/^#/, ''))
  const token = p.get('k')
  if (!token || !/^runewatt_[A-Za-z0-9_-]{8,200}$/.test(token)) return null
  const server = p.get('s')
  return { token, server: server && /^https?:\/\//.test(server) ? server : null }
}

let pending: { token: string; server: string | null } | null = null

/**
 * At startup, before the router reads the address: take the link's secret out of the URL
 * (history, bookmarks, screenshots of the address bar) and keep it for `takePendingShare`.
 */
export function captureShareFromLocation(): void {
  if (typeof location === 'undefined' || location.pathname !== '/share') return
  pending = readShareHash(location.hash)
  if (location.hash) history.replaceState(null, '', '/share')
}

/** The link captured at startup, once. */
export function takePendingShare(): { token: string; server: string | null } | null {
  const p = pending
  pending = null
  return p
}

/** Mirrors the server: every target must be one the dashboard offers for that service. */
export function shareVerdict(info: ShareInfo | null, service: string, entityIds: string[]): ShareVerdict {
  if (!info || entityIds.length === 0) return 'no'
  let pin = false
  for (const e of entityIds) {
    const c = info.calls.find((x) => x.service === service && x.entity_id === e)
    if (!c) return 'no'
    pin ||= c.pin
  }
  return pin ? 'pin' : 'ok'
}
