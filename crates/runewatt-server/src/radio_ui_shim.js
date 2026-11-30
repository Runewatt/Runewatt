// Put first in a radio program's page (radio_ui.rs). The page runs sandboxed, in an origin of its
// own that has no storage or cookies, and reading them there throws. Both programs' pages keep
// settings there, so they get a store that lasts while the page is open instead.
;(() => {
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
