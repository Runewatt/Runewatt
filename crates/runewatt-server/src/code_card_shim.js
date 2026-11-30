// Runewatt's code card frame (docs/code-cards.md#how-a-card-runs).
//
// Served at /api/code_cards/frame/shim.js into a sandboxed frame with an opaque origin and a CSP
// that allows no network but Runewatt's own server. The app sends the card's source and its
// token with postMessage. This shim holds the token, talks to the server's WebSocket, and starts
// the card's code in a dedicated Worker with the network APIs removed. The card draws by sending
// a tree of allowed elements, and the shim builds it. Nothing the card sends becomes markup.
//
// The worker-side code is `boot` below. It's sent as text, so it may use only what it gets.
;(function (root) {
  'use strict'

  /** Removed from the worker before the card's code runs. The CSP holds anything missed to
   * Runewatt's own server, where the card's token is all it has. */
  const BLOCKED = [
    'fetch',
    'XMLHttpRequest',
    'WebSocket',
    'WebSocketStream',
    'EventSource',
    'importScripts',
    'Worker',
    'SharedWorker',
    'WebTransport',
    'RTCPeerConnection',
    'webkitRTCPeerConnection',
    'RTCDataChannel',
    'BroadcastChannel',
    'indexedDB',
    'caches',
    'CacheStorage',
  ]

  const LIMITS = {
    nodes: 2000, // elements and text in one drawing
    depth: 32,
    text: 10000, // characters in one text or attribute
    path: 200000, // characters in an SVG path's `d` or `points`
    draw: 10000, // canvas commands in one drawing
    chars: 1000000, // characters of text, attributes, styles and canvas commands in one drawing
    canvas: 4096, // pixels on a canvas's side
    messages: 200, // messages from the card in one second
    calls: 20, // service calls ...
    callWindowMs: 10000, // ... in this long
    callData: 16384, // bytes of a call's data, as JSON
    quietMs: 5000, // a card that doesn't answer for this long is stopped
  }

  const HTML_TAGS = new Set([
    'div', 'span', 'p', 'strong', 'em', 'b', 'i', 'small', 'h1', 'h2', 'h3', 'h4', 'ul', 'ol', 'li',
    'table', 'thead', 'tbody', 'tr', 'th', 'td', 'br', 'hr', 'button', 'label', 'progress', 'meter',
    'input', 'canvas',
  ])
  const SVG_TAGS = new Set([
    'svg', 'g', 'path', 'circle', 'ellipse', 'rect', 'line', 'polyline', 'polygon', 'text', 'tspan',
    'title', 'defs', 'linearGradient', 'radialGradient', 'stop', 'clipPath', 'mask',
  ])
  const SVG_NS = 'http://www.w3.org/2000/svg'
  const COMMON_ATTRS = new Set(['class', 'title', 'role', 'tabindex', 'lang', 'dir'])
  const HTML_ATTRS = {
    button: ['disabled'],
    input: ['type', 'min', 'max', 'step', 'value', 'checked', 'disabled'],
    progress: ['value', 'max'],
    meter: ['value', 'min', 'max', 'low', 'high', 'optimum'],
    canvas: ['width', 'height'],
    td: ['colspan', 'rowspan'],
    th: ['colspan', 'rowspan', 'scope'],
    ol: ['start', 'reversed'],
  }
  const SVG_ATTRS = new Set([
    'id', 'd', 'cx', 'cy', 'r', 'rx', 'ry', 'x', 'y', 'x1', 'y1', 'x2', 'y2', 'dx', 'dy', 'width',
    'height', 'points', 'viewBox', 'preserveAspectRatio', 'transform', 'fill', 'fill-opacity',
    'fill-rule', 'stroke', 'stroke-width', 'stroke-opacity', 'stroke-linecap', 'stroke-linejoin',
    'stroke-dasharray', 'stroke-dashoffset', 'stroke-miterlimit', 'opacity', 'clip-path',
    'clip-rule', 'mask', 'text-anchor', 'dominant-baseline', 'font-size', 'font-weight',
    'font-family', 'letter-spacing', 'offset', 'stop-color', 'stop-opacity', 'gradientTransform',
    'gradientUnits', 'spreadMethod', 'fx', 'fy', 'pathLength', 'vector-effect', 'paint-order',
  ])
  const INPUT_TYPES = new Set(['range', 'checkbox'])
  const EVENTS = new Set(['click', 'input', 'change', 'pointerdown', 'pointerup', 'pointermove'])
  const CANVAS_CALLS = new Set([
    'fillRect', 'strokeRect', 'clearRect', 'beginPath', 'closePath', 'moveTo', 'lineTo', 'arc',
    'arcTo', 'bezierCurveTo', 'quadraticCurveTo', 'rect', 'roundRect', 'ellipse', 'fill', 'stroke',
    'fillText', 'strokeText', 'save', 'restore', 'translate', 'rotate', 'scale', 'setLineDash',
  ])
  const CANVAS_PROPS = new Set([
    'fillStyle', 'strokeStyle', 'lineWidth', 'lineCap', 'lineJoin', 'miterLimit', 'font',
    'textAlign', 'textBaseline', 'globalAlpha', 'lineDashOffset',
  ])
  const ENTITY = /^[a-z0-9_]+\.[a-z0-9_]+$/
  const SERVICE = /^[a-z0-9_]+\.[a-z0-9_]+$/

  /** A CSS or attribute value that could load something, or hide it in an escape. Gradients
   * by reference (`url(#id)`) are checked apart. */
  const LOADS = /url\s*\(|image-set|image\s*\(|element\s*\(|cross-fade|src\s*\(|\\|@import|expression\s*\(|javascript:/i
  const LOCAL_REF = /^url\(#[A-Za-z][\w-]{0,63}\)$/

  /** A value the card may give a style property or attribute, or null to leave it out. */
  function cleanValue(v, max) {
    if (typeof v === 'number') return Number.isFinite(v) ? String(v) : null
    if (typeof v === 'boolean') return v ? '' : null
    if (typeof v !== 'string' || v.length > max) return null
    if (LOCAL_REF.test(v.trim())) return v.trim()
    return LOADS.test(v) ? null : v
  }

  /** `fontSize` and `font-size` are the same property; custom properties pass as they are. No
   * property that makes an element editable: that would be a text input. */
  function cssName(k) {
    if (k.startsWith('--')) return /^--[a-z0-9-]{1,40}$/i.test(k) ? k : null
    const kebab = k.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase())
    if (/user-modify$/.test(kebab)) return null
    return /^-?[a-z][a-z-]{0,40}$/.test(kebab) ? kebab : null
  }

  function attrAllowed(tag, svg, name) {
    if (COMMON_ATTRS.has(name) || /^aria-[a-z]{1,20}$/.test(name)) return true
    if (svg) return SVG_ATTRS.has(name)
    return (HTML_ATTRS[tag] || []).includes(name)
  }

  // ---------------------------------------------------------------------------------------------
  // Drawing: the card's tree, checked and built into `host`.

  /** Check a drawing before it's built: what's not allowed throws, so a card learns at once. */
  function check(tree) {
    let count = 0
    let chars = 0
    const add = (v) => {
      if (typeof v === 'string') chars += v.length
      else if (Array.isArray(v)) v.forEach(add)
      if (chars > LIMITS.chars) throw new Error(`a drawing holds at most ${LIMITS.chars} characters`)
    }
    const walk = (n, depth, svg) => {
      if (++count > LIMITS.nodes) throw new Error(`a drawing holds at most ${LIMITS.nodes} elements`)
      if (depth > LIMITS.depth) throw new Error(`a drawing nests at most ${LIMITS.depth} deep`)
      if (n === null || typeof n !== 'object') {
        if (String(n).length > LIMITS.text) throw new Error(`a text holds at most ${LIMITS.text} characters`)
        add(String(n))
        return
      }
      for (const v of Object.values(n.attrs || {})) add(String(v))
      for (const v of Object.values(n.style || {})) add(String(v))
      const tag = n.tag
      const inSvg = svg || tag === 'svg'
      if (inSvg ? !SVG_TAGS.has(tag) : !HTML_TAGS.has(tag)) {
        throw new Error(`<${String(tag).slice(0, 40)}> isn't something a card can draw`)
      }
      if (tag === 'input' && !INPUT_TYPES.has(n.attrs && n.attrs.type)) {
        throw new Error('an input is a range or a checkbox')
      }
      if (tag === 'canvas' && n.draw && n.draw.length > LIMITS.draw) {
        throw new Error(`a canvas takes at most ${LIMITS.draw} commands`)
      }
      if (tag === 'canvas') {
        for (const k of ['width', 'height']) {
          const v = n.attrs && n.attrs[k]
          if (v !== undefined && !(Number(v) >= 0 && Number(v) <= LIMITS.canvas)) {
            throw new Error(`a canvas is at most ${LIMITS.canvas} pixels on a side`)
          }
        }
        add(n.draw || [])
      }
      for (const c of n.children || []) walk(c, depth + 1, inSvg && tag !== 'foreignObject')
    }
    walk(tree, 0, false)
  }

  /** Build or update `parent`'s children to match `nodes`, keeping elements that are still the
   * same kind (a slider being dragged stays the one under the finger). */
  function patchChildren(parent, nodes, svg, ctx) {
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i]
      const old = parent.childNodes[i]
      let el
      if (n === null || typeof n !== 'object') {
        const text = String(n)
        if (old && old.nodeType === 3) {
          if (old.data !== text) old.data = text
          continue
        }
        el = parent.ownerDocument.createTextNode(text)
      } else {
        const inSvg = svg || n.tag === 'svg'
        const same =
          old &&
          old.nodeType === 1 &&
          old.localName === n.tag &&
          (old.namespaceURI === SVG_NS) === inSvg &&
          (n.tag !== 'input' || old.type === n.attrs.type)
        el = same ? old : inSvg ? parent.ownerDocument.createElementNS(SVG_NS, n.tag) : parent.ownerDocument.createElement(n.tag)
        patchElement(el, n, inSvg, ctx)
        if (same) continue
      }
      if (old) parent.replaceChild(el, old)
      else parent.appendChild(el)
    }
    while (parent.childNodes.length > nodes.length) parent.removeChild(parent.lastChild)
  }

  function patchElement(el, n, svg, ctx) {
    const attrs = n.attrs || {}
    const keep = new Set()
    for (const name of Object.keys(attrs)) {
      if (!attrAllowed(n.tag, svg, name)) continue
      const max = name === 'd' || name === 'points' ? LIMITS.path : LIMITS.text
      const v = cleanValue(attrs[name], max)
      if (v === null) continue
      keep.add(name)
      if (n.tag === 'input' && name === 'value') {
        // Not while it's being moved: the card's next drawing would pull it back.
        if (el.ownerDocument.activeElement !== el && el.value !== v) el.value = v
      } else if (n.tag === 'input' && name === 'checked') {
        el.checked = true
      } else if (el.getAttribute(name) !== v) {
        el.setAttribute(name, v)
      }
    }
    if (n.tag === 'input' && !keep.has('checked')) el.checked = false
    for (const a of Array.from(el.attributes)) if (!keep.has(a.name)) el.removeAttribute(a.name)
    if (n.tag === 'button') el.type = 'button'
    // Styles go through the CSS object model, which the CSP allows, one checked value each.
    el.style.cssText = ''
    const style = n.style || {}
    for (const k of Object.keys(style)) {
      const name = cssName(k)
      const v = name && cleanValue(style[k], LIMITS.text)
      if (name && v !== null && v !== '') el.style.setProperty(name, v)
    }
    if (el.getAttribute('style') === '') el.removeAttribute('style')
    // Handlers are numbers the worker gave; one listener per kind reads the current one.
    const on = {}
    for (const [k, h] of Object.entries(n.on || {})) if (EVENTS.has(k) && Number.isInteger(h)) on[k] = h
    el.__rw = on
    for (const k of Object.keys(on)) {
      el.__rwListening = el.__rwListening || new Set()
      if (!el.__rwListening.has(k)) {
        el.__rwListening.add(k)
        el.addEventListener(k, (e) => ctx.event(el, k, e))
      }
    }
    if (n.tag === 'canvas') drawCanvas(el, n.draw || [])
    else patchChildren(el, n.children || [], svg, ctx)
  }

  function plainArg(a) {
    if (typeof a === 'number') return Number.isFinite(a)
    if (typeof a === 'string') return a.length <= LIMITS.text && !LOADS.test(a)
    return typeof a === 'boolean' || (Array.isArray(a) && a.length <= 64 && a.every((x) => typeof x === 'number'))
  }

  /** A canvas is drawn afresh with the commands the card sends: `[name, ...args]`. */
  function drawCanvas(el, commands) {
    const c = el.getContext && el.getContext('2d')
    if (!c) return
    c.setTransform(1, 0, 0, 1, 0, 0)
    c.clearRect(0, 0, el.width, el.height)
    c.save()
    for (const cmd of commands) {
      if (!Array.isArray(cmd) || typeof cmd[0] !== 'string') continue
      const [name, ...args] = cmd
      if (!args.every(plainArg)) continue
      if (CANVAS_CALLS.has(name)) c[name](...args)
      else if (CANVAS_PROPS.has(name) && args.length === 1) c[name] = args[0]
    }
    c.restore()
  }

  /** What an event tells the card: a control's value, or where a pointer is in the element. */
  function detail(el, kind, e) {
    const d = {}
    if (el.localName === 'input') {
      d.value = el.type === 'range' ? Number(el.value) : el.value
      d.checked = el.checked
    }
    if (kind.startsWith('pointer') || kind === 'click') {
      const r = el.getBoundingClientRect()
      d.x = (e.clientX || 0) - r.left
      d.y = (e.clientY || 0) - r.top
      d.width = r.width
      d.height = r.height
    }
    return d
  }

  // ---------------------------------------------------------------------------------------------
  // The worker. Sent as text: `(boot)(BLOCKED)`, then the card's source, then the start.

  function boot(blocked) {
    for (let p = self; p; p = Object.getPrototypeOf(p)) {
      for (const k of blocked) {
        try {
          delete p[k]
        } catch (e) {
          /* not ours to remove */
        }
      }
    }
    for (const k of blocked) {
      if (k in self) {
        try {
          Object.defineProperty(self, k, { value: undefined, configurable: false, writable: false })
        } catch (e) {
          /* already gone */
        }
      }
    }
    const post = self.postMessage.bind(self)
    const fail = (e) => post({ t: 'error', message: String((e && e.message) || e).slice(0, 500) })
    let handlers = new Map()
    let nextHandler = 1
    const pending = new Map()
    let nextCall = 1
    const listeners = []
    let entry = null
    let started = false

    /** The card's tree, made plain: functions become handler numbers. */
    const encode = (n) => {
      if (n === null || n === undefined || n === false || n === true) return null
      if (typeof n !== 'object') return String(n)
      const out = { tag: String(n.tag), attrs: {}, style: {}, on: {}, children: [] }
      const props = n.props || {}
      for (const k of Object.keys(props)) {
        const v = props[k]
        if (typeof v === 'function' && /^on[A-Za-z]+$/.test(k)) {
          const h = nextHandler++
          handlers.set(h, v)
          out.on[k.slice(2).toLowerCase()] = h
        } else if (k === 'style' && v && typeof v === 'object') {
          for (const s of Object.keys(v)) if (typeof v[s] === 'string' || typeof v[s] === 'number') out.style[s] = v[s]
        } else if (k === 'draw' && Array.isArray(v)) {
          out.draw = v.map((c) => (Array.isArray(c) ? c.map((a) => (Array.isArray(a) ? a.slice() : a)) : null))
        } else if (k === 'className' && typeof v === 'string') {
          out.attrs.class = v
        } else if (['string', 'number', 'boolean'].includes(typeof v)) {
          if (v !== false) out.attrs[k] = v
        }
      }
      for (const c of n.children || []) {
        const e = encode(c)
        if (e !== null) out.children.push(e)
      }
      return out
    }

    const changed = (what) => {
      for (const fn of listeners) {
        try {
          fn(what)
        } catch (e) {
          fail(e)
        }
      }
    }

    const rw = {
      states: {},
      config: {},
      theme: {},
      size: { width: 0, height: 0 },
      /** `fn(what)` after the states, the size, the theme or the config change. */
      on(fn) {
        if (typeof fn === 'function') listeners.push(fn)
      },
      /** An element: `rw.h('button', {onClick: () => …}, 'Toggle')`. */
      h(tag, props, ...children) {
        return { tag, props: props || {}, children: children.flat(Infinity) }
      },
      render(tree) {
        handlers = new Map()
        post({ t: 'render', tree: encode(tree) })
      },
      /** `rw.call('light.toggle', 'light.kitchen', {})`: resolves when the server answers. */
      call(service, target, data) {
        return new Promise((resolve, reject) => {
          const id = nextCall++
          pending.set(id, { resolve, reject })
          post({ t: 'call', id, service: String(service), target, data: data === undefined ? {} : data })
        })
      },
    }

    self.addEventListener('unhandledrejection', (e) => fail(e.reason))
    self.addEventListener('message', (e) => {
      const m = e.data || {}
      if (m.t === 'ping') return post({ t: 'pong' })
      if (m.t === 'init') {
        rw.states = m.states
        rw.config = m.config
        rw.theme = m.theme
        rw.size = m.size
        if (started) return
        started = true
        if (typeof entry !== 'function') return fail('The card defines no function card(rw).')
        try {
          const r = entry(rw)
          if (r && typeof r.then === 'function') r.then(null, fail)
        } catch (err) {
          fail(err)
        }
        return
      }
      if (m.t === 'states') {
        const next = Object.assign({}, rw.states)
        for (const id of Object.keys(m.changed)) {
          if (m.changed[id] === null) delete next[id]
          else next[id] = m.changed[id]
        }
        rw.states = next
        return changed('states')
      }
      if (m.t === 'config' || m.t === 'theme' || m.t === 'size') {
        rw[m.t] = m.value
        return changed(m.t)
      }
      if (m.t === 'event') {
        const h = handlers.get(m.h)
        if (!h) return
        try {
          const r = h(m.detail)
          if (r && typeof r.then === 'function') r.then(null, fail)
        } catch (err) {
          fail(err)
        }
        return
      }
      if (m.t === 'called') {
        const p = pending.get(m.id)
        if (!p) return
        pending.delete(m.id)
        if (m.ok) p.resolve(m.result === undefined ? null : m.result)
        else p.reject(new Error(m.error || 'The call was refused'))
      }
    })
    self.__runewattStart = (fn) => {
      entry = fn
      delete self.__runewattStart
    }
    return rw
  }

  function workerSource(source) {
    return (
      `(${boot.toString()})(${JSON.stringify(BLOCKED)});\n` +
      source +
      '\n;self.__runewattStart && self.__runewattStart(typeof card === "function" ? card : undefined);\n'
    )
  }

  // ---------------------------------------------------------------------------------------------
  // Talking to the server, with the card's token only.

  /** HA's compressed state stream into plain states: `{id: {entity_id, state, attributes,
   * last_changed}}`. Returns the ids that changed (null when removed). */
  function applyCompressed(states, msg) {
    const changed = {}
    const plain = (id, c) => ({
      entity_id: id,
      state: c.s,
      attributes: c.a || {},
      last_changed: Math.round((c.lc || 0) * 1000),
      last_updated: Math.round((c.lu || c.lc || 0) * 1000),
    })
    for (const [id, c] of Object.entries(msg.a || {})) changed[id] = states[id] = plain(id, c)
    for (const [id, d] of Object.entries(msg.c || {})) {
      const cur = states[id]
      if (!cur) continue
      const next = Object.assign({}, cur, { attributes: Object.assign({}, cur.attributes) })
      const add = d['+'] || {}
      if ('s' in add) next.state = add.s
      if (add.a) Object.assign(next.attributes, add.a)
      if ('lc' in add) next.last_changed = next.last_updated = Math.round(add.lc * 1000)
      if ('lu' in add) next.last_updated = Math.round(add.lu * 1000)
      for (const k of (d['-'] && d['-'].a) || []) delete next.attributes[k]
      changed[id] = states[id] = next
    }
    for (const id of msg.r || []) {
      delete states[id]
      changed[id] = null
    }
    return changed
  }

  /** A call the card asked for, as the server's `call_service`, or a reason it isn't one. */
  function callMessage(m) {
    if (typeof m.service !== 'string' || !SERVICE.test(m.service)) return { error: 'A service is "domain.service"' }
    let t = m.target
    if (t && typeof t === 'object' && !Array.isArray(t)) t = t.entity_id
    const ids = typeof t === 'string' ? [t] : Array.isArray(t) ? t : []
    if (ids.length === 0 || ids.length > 32 || !ids.every((i) => typeof i === 'string' && ENTITY.test(i))) {
      return { error: 'A call names its entities: "light.kitchen", or a list of them' }
    }
    let data
    try {
      data = JSON.stringify(m.data === undefined ? {} : m.data)
    } catch (e) {
      return { error: "The call's data isn't JSON" }
    }
    if (!data.startsWith('{') || data.length > LIMITS.callData) {
      return { error: `A call's data is an object of at most ${LIMITS.callData} bytes` }
    }
    const [domain, service] = m.service.split('.')
    return { message: { type: 'call_service', domain, service, target: { entity_id: ids }, service_data: JSON.parse(data) } }
  }

  // ---------------------------------------------------------------------------------------------
  // The frame: what the app sends, the socket and the worker.

  function run() {
    const doc = root.document
    const host = doc.getElementById('card')
    let started = false
    let token = null
    let source = ''
    let config = {}
    let theme = {}
    let size = { width: 0, height: 0 }
    let states = {}
    let ws = null
    let wsId = 1
    let subscription = 0
    let snapshotNext = false // the first event after subscribing holds every state
    let waitingForToken = false
    let retry = 1000
    let worker = null
    let stopped = false
    let lastPong = Date.now()
    let messageWindow = 0
    let messages = 0
    let lastError = 0
    let drawing = null
    let drawn = false
    const callsFor = new Map() // ws id -> card's call id
    let callTimes = []

    const toApp = (m) => root.parent.postMessage(Object.assign({ rw: '' }, m), '*')
    const say = (text) => {
      host.replaceChildren()
      const p = doc.createElement('p')
      p.className = 'rw-message'
      p.textContent = text
      host.appendChild(p)
    }
    const stop = (text) => {
      stopped = true
      if (worker) worker.terminate()
      worker = null
      if (ws) ws.close()
      say(text)
      toApp({ rw: 'error', message: text })
    }
    const toCard = (m) => worker && worker.postMessage(m)

    const ctx = {
      event(el, kind, e) {
        const h = el.__rw && el.__rw[kind]
        if (h && !stopped) toCard({ t: 'event', h, detail: detail(el, kind, e) })
      },
    }

    const setTheme = (t) => {
      theme = {}
      // The app's light or dark, so the frame stays see-through over the card.
      const scheme = t && t.scheme
      doc.documentElement.style.colorScheme = scheme === 'light' || scheme === 'dark' ? scheme : ''
      for (const [k, v] of Object.entries(t || {})) {
        const value = cleanValue(v, 200)
        if (/^[a-z][a-z0-9-]{0,30}$/.test(k) && value) {
          theme[k] = value
          doc.documentElement.style.setProperty('--rw-' + k, value)
        }
      }
    }

    function draw() {
      drawn = false
      if (!drawing || stopped) return
      try {
        check(drawing)
        patchChildren(host, [drawing], false, ctx)
      } catch (e) {
        stop(`This card can't be drawn: ${e.message}`)
      }
    }

    function startWorker() {
      const url = URL.createObjectURL(new Blob([workerSource(source)], { type: 'text/javascript' }))
      worker = new Worker(url)
      URL.revokeObjectURL(url)
      lastPong = Date.now()
      worker.onerror = (e) => {
        e.preventDefault()
        stop(`This card has an error: ${e.message || 'it failed to start'}`)
      }
      worker.onmessage = (e) => {
        if (stopped) return
        const m = e.data || {}
        // Only an answer to a ping shows the card is listening: a card that sends and sends
        // isn't, and one that sends too much is stopped.
        const now = Date.now()
        if (now - messageWindow >= 1000) {
          messageWindow = now
          messages = 0
        }
        if (++messages > LIMITS.messages) return stop('This card sends too much, so it was stopped.')
        if (m.t === 'pong') {
          lastPong = now
        } else if (m.t === 'render') {
          drawing = m.tree
          if (!drawn) {
            drawn = true
            root.requestAnimationFrame(draw)
          }
        } else if (m.t === 'call') {
          const now = Date.now()
          callTimes = callTimes.filter((t) => now - t < LIMITS.callWindowMs)
          const c = callMessage(m)
          if (c.error || callTimes.length >= LIMITS.calls || !ws || ws.readyState !== 1) {
            const error = c.error || (callTimes.length >= LIMITS.calls ? 'Too many calls: wait a moment' : "Runewatt can't be reached")
            return toCard({ t: 'called', id: m.id, ok: false, error })
          }
          callTimes.push(now)
          const id = wsId++
          callsFor.set(id, m.id)
          ws.send(JSON.stringify(Object.assign({ id }, c.message)))
        } else if (m.t === 'error' && now - lastError >= 1000) {
          // At most one a second.
          lastError = now
          toApp({ rw: 'error', message: String(m.message).slice(0, 500) })
          // eslint-disable-next-line no-console
          console.warn('code card:', String(m.message).slice(0, 500))
        }
      }
      toCard({ t: 'init', states, config, theme, size })
    }

    function connect() {
      if (stopped) return
      const scheme = root.location.protocol === 'https:' ? 'wss:' : 'ws:'
      ws = new WebSocket(`${scheme}//${root.location.host}/api/websocket`)
      ws.onmessage = (e) => {
        let m
        try {
          m = JSON.parse(e.data)
        } catch (err) {
          return
        }
        if (m.type === 'auth_required') return ws.send(JSON.stringify({ type: 'auth', access_token: token }))
        if (m.type === 'auth_invalid') {
          // Expired or revoked: the app is asked for a new one, and the socket waits for it.
          waitingForToken = true
          toApp({ rw: 'token' })
          return
        }
        if (m.type === 'auth_ok') {
          retry = 1000
          subscription = wsId++
          snapshotNext = true
          ws.send(JSON.stringify({ id: subscription, type: 'subscribe_entities' }))
          return
        }
        if (m.type === 'event' && m.id === subscription) {
          let changed
          if (snapshotNext) {
            // After a reconnection, what's missing from the snapshot is gone.
            snapshotNext = false
            const before = states
            states = {}
            changed = applyCompressed(states, m.event)
            for (const id of Object.keys(before)) if (!(id in states)) changed[id] = null
            if (!worker) return startWorker()
          } else {
            changed = applyCompressed(states, m.event)
          }
          if (Object.keys(changed).length) toCard({ t: 'states', changed })
          return
        }
        if (m.type === 'result' && callsFor.has(m.id)) {
          const id = callsFor.get(m.id)
          callsFor.delete(m.id)
          toCard({ t: 'called', id, ok: !!m.success, error: m.error && m.error.message })
        }
      }
      ws.onclose = () => {
        ws = null
        for (const id of callsFor.values()) toCard({ t: 'called', id, ok: false, error: "Runewatt can't be reached" })
        callsFor.clear()
        subscription = 0
        if (stopped || waitingForToken) return
        setTimeout(connect, retry)
        retry = Math.min(retry * 2, 30000)
      }
    }

    root.setInterval(() => {
      if (!worker || stopped) return
      if (Date.now() - lastPong > LIMITS.quietMs) {
        stop('This card stopped answering, so it was stopped.')
        return
      }
      toCard({ t: 'ping' })
    }, 1000)

    root.addEventListener('message', (e) => {
      if (e.source !== root.parent) return
      const m = e.data || {}
      if (m.rw === 'start' && !started) {
        if (typeof m.source !== 'string' || typeof m.token !== 'string') return
        started = true
        source = m.source
        token = m.token
        config = m.config || {}
        size = m.size || size
        setTheme(m.theme)
        say('Loading…')
        connect()
      } else if (m.rw === 'token' && typeof m.token === 'string') {
        // A renewed token is used from the next connection; a refused one reconnects now.
        token = m.token
        if (waitingForToken && started && !stopped) {
          waitingForToken = false
          if (!ws) connect()
        }
      } else if (m.rw === 'size' && m.size) {
        size = { width: Number(m.size.width) || 0, height: Number(m.size.height) || 0 }
        toCard({ t: 'size', value: size })
      } else if (m.rw === 'theme') {
        setTheme(m.theme)
        toCard({ t: 'theme', value: theme })
      } else if (m.rw === 'config') {
        config = m.config || {}
        toCard({ t: 'config', value: config })
      }
    })
    toApp({ rw: 'ready' })
  }

  const api = { BLOCKED, LIMITS, check, patchChildren, cleanValue, cssName, boot, workerSource, applyCompressed, callMessage }
  if (root.__RUNEWATT_CARD_TEST__) root.__RUNEWATT_CARD_TEST__.api = api
  else run()
})(self)
