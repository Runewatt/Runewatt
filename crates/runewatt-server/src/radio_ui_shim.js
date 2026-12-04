// Put first in a radio program's page (radio_ui.rs). The page runs sandboxed, in an origin of its
// own that has no storage or cookies, and reading them there throws. Both programs' pages keep
// settings there, so they get a store that lasts while the page is open instead.
;(() => {
  const csrf = /*RADIO_CSRF*/null
  if (csrf) {
    const root = location.pathname.match(/^\/api\/radios\/[^/]+\/ui\/[^/]+\//)?.[0]
    const own = value => {
      const u = new URL(value, location.href)
      return u.origin === new URL(location.href).origin && root && u.pathname.startsWith(root)
    }
    const fetch = window.fetch.bind(window)
    window.fetch = (input, init = {}) => {
      if (!own(input instanceof Request ? input.url : input)) return fetch(input, init)
      const headers = new Headers(init.headers ?? (input instanceof Request ? input.headers : undefined))
      headers.set('x-runewatt-radio', csrf)
      return fetch(input, { ...init, headers, credentials: 'include' })
    }
    const open = XMLHttpRequest.prototype.open
    const send = XMLHttpRequest.prototype.send
    const requests = new WeakSet()
    XMLHttpRequest.prototype.open = function(method, url, ...args) {
      if (own(url)) requests.add(this); else requests.delete(this)
      return open.call(this, method, url, ...args)
    }
    XMLHttpRequest.prototype.send = function(body) {
      if (requests.has(this)) {
        this.withCredentials = true
        this.setRequestHeader('x-runewatt-radio', csrf)
      }
      return send.call(this, body)
    }
    const Socket = window.WebSocket
    window.WebSocket = class extends Socket {
      constructor(url, protocols = []) {
        const u = new URL(url, location.href)
        const http = new URL(u.href.replace(/^ws/, 'http'))
        super(url, own(http.href) ? [...(typeof protocols === 'string' ? [protocols] : protocols), `runewatt-radio.${csrf}`] : protocols)
      }
    }
  }
  const store = () => {
    const m = new Map()
    const api = {
      get length() {
        return m.size
      },
      key: (i) => [...m.keys()][i] ?? null,
      getItem: (k) => (m.has(String(k)) ? m.get(String(k)) : null),
      setItem: (k, v) => void m.set(String(k), String(v)),
      removeItem: (k) => void m.delete(String(k)),
      clear: () => m.clear(),
    }
    return new Proxy(api, {
      get: (t, p) => (p in t ? t[p] : typeof p === 'string' && m.has(p) ? m.get(p) : undefined),
      set: (t, p, v) => (t.setItem(p, v), true),
      deleteProperty: (t, p) => (t.removeItem(p), true),
      has: (t, p) => p in t || m.has(String(p)),
      ownKeys: () => [...m.keys()],
      getOwnPropertyDescriptor: (t, p) =>
        m.has(String(p)) ? { value: m.get(String(p)), enumerable: true, configurable: true, writable: true } : undefined,
    })
  }
  for (const name of ['localStorage', 'sessionStorage']) {
    try {
      void window[name].length
    } catch {
      Object.defineProperty(window, name, { value: store(), configurable: true })
    }
  }
  try {
    void document.cookie
  } catch {
    Object.defineProperty(document, 'cookie', { get: () => '', set: () => {}, configurable: true })
  }
})()
