// Code cards to start from (docs/code-cards.md, "Examples"). The editor's New card begins with the
// first one. Each is checked by codecards/shim.test.ts: it must pass validateCodeCard and draw in
// the real shim without breaking a rule.
import { t, type Key } from '@/i18n'
import type { CodeCard } from './model'

export interface CodeCardExample extends CodeCard {
  /** One line for the editor's "Start from" list. */
  blurb: string
}

const lightsOn = `// rw.states holds the entities this card reads (Reads, below), and
// rw.on(draw) redraws it when they change. rw.config is what the dashboard
// hands it, and var(--rw-accent) and friends are the dashboard's colors.
function card(rw) {
  const draw = () => {
    const lights = Object.values(rw.states).filter((s) => s.entity_id.startsWith('light.'))
    const on = lights.filter((s) => s.state === 'on')
    rw.render(
      rw.h('div', { style: { display: 'grid', gap: '4px' } },
        rw.h('strong', { style: { fontSize: '32px' } }, \`\${on.length} of \${lights.length}\`),
        rw.h('span', { style: { color: 'var(--rw-muted)' } }, 'lights on'),
        on.length > 0 &&
          rw.h('button', { onClick: () => rw.call('light.turn_off', on.map((s) => s.entity_id)) }, 'Turn them off'),
      ),
    )
  }
  rw.on(draw)
  draw()
}
`

const floorPlan = `// Rooms drawn in SVG, each lit when its light is on. Tap a room to toggle it.
// Without a config it draws three rooms with the first lights it reads. Give
// the dashboard card a config to draw yours, in any units:
// {"rooms": [{"name": "Kitchen", "light": "light.kitchen", "x": 0, "y": 0, "w": 6, "h": 4}]}
function card(rw) {
  const sample = [
    { name: 'Kitchen', x: 0, y: 0, w: 6, h: 4 },
    { name: 'Living room', x: 6, y: 0, w: 6, h: 6 },
    { name: 'Hall', x: 0, y: 4, w: 6, h: 2 },
  ]
  const draw = () => {
    const rooms = Array.isArray(rw.config.rooms) && rw.config.rooms.length ? rw.config.rooms : sample
    const lights = Object.keys(rw.states).filter((id) => id.startsWith('light.'))
    const width = Math.max(...rooms.map((r) => r.x + r.w))
    const height = Math.max(...rooms.map((r) => r.y + r.h))
    rw.render(
      rw.h('svg', { viewBox: \`-0.2 -0.2 \${width + 0.4} \${height + 0.4}\`, style: { width: '100%', height: '100%' } },
        ...rooms.map((r, i) => {
          const light = r.light || lights[i]
          const on = rw.states[light]?.state === 'on'
          return rw.h('g', { onClick: () => light && rw.call('light.toggle', light), style: { cursor: light ? 'pointer' : 'default' } },
            rw.h('rect', {
              x: r.x, y: r.y, width: r.w, height: r.h, rx: 0.3, 'stroke-width': 0.08,
              style: { fill: on ? 'var(--rw-accent)' : 'var(--rw-surface)', stroke: 'var(--rw-border)' },
            }),
            rw.h('text', {
              x: r.x + r.w / 2, y: r.y + r.h / 2, 'text-anchor': 'middle', 'dominant-baseline': 'middle', 'font-size': 0.6,
              style: { fill: on ? 'var(--rw-accent-ink)' : 'var(--rw-text)' },
            }, r.name),
          )
        }),
      ),
    )
  }
  rw.on(draw)
  draw()
}
`

const temperatures = `// Every temperature sensor it can read, warmest first, as bars on a canvas.
// A canvas can't read CSS, so its colors come from rw.theme.
function card(rw) {
  const draw = () => {
    const temps = Object.values(rw.states)
      .filter((s) => s.attributes.device_class === 'temperature' && Number.isFinite(parseFloat(s.state)))
      .map((s) => ({ name: s.attributes.friendly_name || s.entity_id, value: parseFloat(s.state), unit: s.attributes.unit_of_measurement || '' }))
      .sort((a, b) => b.value - a.value)
      .slice(0, 8)
    if (!temps.length) return rw.render(rw.h('p', {}, 'No temperature sensors to show.'))
    const width = Math.max(1, Math.floor(rw.size.width))
    const height = Math.max(1, Math.floor(rw.size.height))
    const row = height / temps.length
    const top = Math.max(...temps.map((t) => t.value), 1)
    const label = width * 0.4
    const commands = [['font', \`\${Math.round(Math.min(14, row * 0.45))}px system-ui, sans-serif\`], ['textBaseline', 'middle']]
    temps.forEach((t, i) => {
      const mid = i * row + row / 2
      const bar = Math.max(2, (width - label - 64) * Math.max(0, t.value) / top)
      commands.push(
        ['fillStyle', rw.theme.text || '#222'], ['textAlign', 'left'], ['fillText', t.name, 8, mid, label - 16],
        ['fillStyle', rw.theme.accent || 'teal'], ['fillRect', label, mid - row * 0.3, bar, row * 0.6],
        ['fillStyle', rw.theme.muted || '#666'], ['fillText', \`\${t.value}\${t.unit}\`, label + bar + 6, mid],
      )
    })
    rw.render(rw.h('canvas', { width, height, draw: commands, style: { width: '100%', height: '100%' } }))
  }
  rw.on(draw)
  draw()
}
`

const thermostat = `// One thermostat: the climate entity in rw.config.entity, or the first it
// reads. Shows the room's temperature and nudges the target up or down.
function card(rw) {
  const draw = () => {
    const id = rw.config.entity || Object.keys(rw.states).find((e) => e.startsWith('climate.'))
    const s = rw.states[id]
    if (!s) return rw.render(rw.h('p', {}, 'No thermostat to show.'))
    const a = s.attributes
    const step = a.target_temp_step || 0.5
    const set = (t) => rw.call('climate.set_temperature', id, { temperature: Math.round(t / step) * step })
    rw.render(
      rw.h('div', { style: { display: 'grid', gap: '8px', justifyItems: 'center', alignContent: 'center', height: '100%', textAlign: 'center' } },
        rw.h('span', { style: { color: 'var(--rw-muted)' } }, a.friendly_name || id),
        rw.h('strong', { style: { fontSize: '40px', lineHeight: '1' } }, a.current_temperature ?? '–', '°'),
        typeof a.temperature !== 'number'
          ? rw.h('span', {}, s.state)
          : rw.h('div', { style: { display: 'flex', gap: '12px', alignItems: 'center' } },
              rw.h('button', { onClick: () => set(a.temperature - step), 'aria-label': 'Cooler' }, '−'),
              rw.h('span', {}, \`Set to \${a.temperature}°\`),
              rw.h('button', { onClick: () => set(a.temperature + step), 'aria-label': 'Warmer' }, '+'),
            ),
      ),
    )
  }
  rw.on(draw)
  draw()
}
`

/** An example whose name and blurb are in the reader's language. */
function example(x: Omit<CodeCardExample, 'name' | 'blurb'>, name: Key, blurb: Key): CodeCardExample {
  return {
    ...x,
    get name() {
      return t(name)
    },
    get blurb() {
      return t(blurb)
    },
  }
}

export const EXAMPLES: CodeCardExample[] = [
  example({ id: 'lights-on', reads: ['light.*'], calls: ['light.turn_off'], height: 2, source: lightsOn }, 'cc.x_lights', 'cc.xb_lights'),
  example({ id: 'floor-plan', reads: ['light.*'], calls: ['light.toggle'], height: 3, source: floorPlan }, 'cc.x_plan', 'cc.xb_plan'),
  example({ id: 'temperatures', reads: ['sensor.*'], calls: [], height: 3, source: temperatures }, 'cc.x_temps', 'cc.xb_temps'),
  example({ id: 'thermostat', reads: ['climate.*'], calls: ['climate.set_temperature'], height: 2, source: thermostat }, 'cc.x_thermo', 'cc.xb_thermo'),
]
