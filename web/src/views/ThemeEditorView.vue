<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { useThemeStore } from '@/stores/theme'
import { useToasts } from '@/stores/toasts'
import { domainOf } from '@/utils/entity'
import DashboardCanvas from '@/dashboards/DashboardCanvas.vue'
import ThemeSwatch from '@/dashboards/ThemeSwatch.vue'
import { useDashboards } from '@/dashboards/store'
import { CARD_TYPES, type CardStyle, type CardType, type Dashboard, type DashboardTheme, type ThemeEntry } from '@/dashboards/types'
import { DENSITY, FONT_CHOICES, ICON_STYLES, MOTION, STATE_KEYS, contrast, fromAppTheme, normalizeHex, validateDashboardTheme } from '@/dashboards/theme'
import { CARD_INFO } from '@/dashboards/model'

const hass = useHass()
const app = useThemeStore()
const store = useDashboards()
const toasts = useToasts()

const draft = ref<DashboardTheme | null>(null)
const source = ref<ThemeEntry | null>(null)
const cardKey = ref<'default' | CardType>('default')
const applyTo = ref('')
const fileInput = ref<HTMLInputElement | null>(null)

onMounted(async () => {
  if (store.supported === null) await store.refreshList()
  await store.refreshThemes()
  const first = store.themes.find((t) => t.source === 'user') ?? store.themes[0]
  if (first) select(first)
  else startFromApp()
})

const clone = <T,>(v: T): T => JSON.parse(JSON.stringify(v)) as T
const readonly = computed(() => source.value?.source === 'pack')

function select(t: ThemeEntry) {
  source.value = t
  draft.value = clone(t.theme)
}
function uniqueId(base: string) {
  const taken = new Set(store.themes.filter((t) => t.source === 'user').map((t) => t.theme.id))
  let id = base.slice(0, 36).replace(/-+$/, '')
  for (let n = 2; taken.has(id); n++) id = `${base.slice(0, 34)}-${n}`
  return id
}
function startFromApp() {
  const t = fromAppTheme(app.active as unknown as Parameters<typeof fromAppTheme>[0])
  if (!t) return
  t.id = uniqueId(`${app.active.id}-custom`)
  source.value = null
  draft.value = t
}
function duplicate() {
  if (!draft.value) return
  const t = clone(draft.value)
  t.id = uniqueId(`${t.id}-copy`)
  t.name = `${t.name} (copy)`.slice(0, 48)
  source.value = null
  draft.value = t
}

const check = computed(() => (draft.value ? validateDashboardTheme(draft.value, null) : null))
const errors = computed(() => (check.value && !check.value.ok ? check.value.errors : []))

// ---------- field helpers ----------
const set = (fn: (t: DashboardTheme) => void) => {
  if (!draft.value || readonly.value) return
  const t = clone(draft.value)
  fn(t)
  draft.value = t
}
const PALETTE_GROUPS: { title: string; keys: string[] }[] = [
  { title: 'Surfaces', keys: ['bg', 'surface', 'surface-2', 'surface-3', 'line'] },
  { title: 'Text', keys: ['ink', 'ink-muted'] },
  { title: 'Accent and signals', keys: ['accent', 'accent-ink', 'on', 'warn', 'danger', 'glow'] },
]
const LABELS: Record<string, string> = {
  bg: 'Page', surface: 'Cards', 'surface-2': 'Raised', 'surface-3': 'Pressed', line: 'Lines', ink: 'Text', 'ink-muted': 'Quiet text',
  accent: 'Accent', 'accent-ink': 'Text on accent', on: 'Switched on', warn: 'Warning', danger: 'Danger', glow: 'Bulb glow',
  light: 'Light on', heat: 'Heating', cool: 'Cooling', open: 'Open', locked: 'Locked', alarm: 'Alarm', motion: 'Motion',
}
function setPalette(k: string, v: string) {
  const c = normalizeHex(v, false)
  if (c) set((t) => (t.palette[k] = c))
}
function setState(k: string, v: string) {
  const c = normalizeHex(v, false)
  if (c) set((t) => (t.states = { ...(t.states ?? {}), [k]: c }))
}
const ratio = (fg: string, bg: string) => {
  const a = draft.value?.palette[fg]
  const b = draft.value?.palette[bg]
  return a && b ? contrast(a, b) : null
}
const cardStyle = computed<CardStyle>(() => draft.value?.cards?.[cardKey.value] ?? {})
function setCard(patch: Partial<CardStyle> & Record<string, unknown>) {
  set((t) => {
    const cards = { ...(t.cards ?? {}) }
    const next: Record<string, unknown> = { ...(cards[cardKey.value] ?? {}), ...patch }
    for (const [k, v] of Object.entries(next)) if (v === undefined || v === '') delete next[k]
    if (Object.keys(next).length) cards[cardKey.value] = next as CardStyle
    else delete cards[cardKey.value]
    t.cards = cards
    if (!Object.keys(cards).length) delete t.cards
  })
}
const SHADOWS: Record<string, CardStyle['shadow']> = {
  none: [],
  soft: [{ x: 0, y: 4, blur: 16, spread: -4, color: '#0000002e' }],
  lifted: [{ x: 0, y: 2, blur: 4, spread: 0, color: '#00000024' }, { x: 0, y: 14, blur: 32, spread: -8, color: '#00000040' }],
  glow: [{ x: 0, y: 10, blur: 30, spread: -6, color: '#00000000' }],
}
function shadowPreset(name: string) {
  if (name === 'glow') {
    const a = draft.value?.palette.accent ?? '#ffffff'
    setCard({ shadow: [{ x: 0, y: 10, blur: 30, spread: -6, color: `${a}55` }] })
  } else setCard({ shadow: SHADOWS[name] })
}
const shadowName = computed(() => {
  const s = cardStyle.value.shadow
  if (!s) return 'theme'
  if (!s.length) return 'none'
  if (s.length === 2) return 'lifted'
  return s[0]!.color.endsWith('55') ? 'glow' : 'soft'
})

const bgKind = computed(() => draft.value?.background?.kind ?? 'none')
function setBgKind(k: string) {
  set((t) => {
    const p = t.palette
    if (k === 'none') delete t.background
    else if (k === 'solid') t.background = { kind: 'solid', color: p.bg! }
    else if (k === 'gradient') t.background = { kind: 'gradient', angle: 160, stops: [{ color: p.bg!, at: 0 }, { color: p['surface-2'] ?? p.surface!, at: 100 }] }
    else if (k === 'image') {
      const img = packImages.value[0]
      if (img) t.background = { kind: 'image', asset: img.asset, fit: 'cover', dim: 0.55 }
    }
  })
}
/** Images available to user themes: those in installed theme packs. */
const packImages = computed(() => {
  const out: { asset: string; from: string }[] = []
  for (const t of store.themes)
    if (t.source === 'pack' && t.theme.background?.kind === 'image' && !out.some((o) => o.asset === (t.theme.background as { asset: string }).asset))
      out.push({ asset: t.theme.background.asset, from: `${t.pack_name} · ${t.theme.name}` })
  return out
})

// ---------- save / import / export ----------
async function save() {
  if (!draft.value || errors.value.length) return
  const saved = await store.saveTheme(draft.value)
  if (saved) {
    const entry = store.themes.find((t) => t.ref === `user:${saved.id}`)
    if (entry) select(entry)
  }
}
async function remove() {
  if (!source.value || source.value.source !== 'user') return
  if (await store.deleteTheme(source.value.theme.id)) {
    const first = store.themes[0]
    if (first) select(first)
    else startFromApp()
  }
}
function exportTheme() {
  if (!draft.value) return
  const url = URL.createObjectURL(new Blob([JSON.stringify(draft.value, null, 2)], { type: 'application/json' }))
  const a = document.createElement('a')
  a.href = url
  a.download = `${draft.value.id}.runewatt-theme.json`
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
async function importTheme(ev: Event) {
  const f = (ev.target as HTMLInputElement).files?.[0]
  ;(ev.target as HTMLInputElement).value = ''
  if (!f || f.size > 64 * 1024) return toasts.push('Theme files are small JSON documents (under 64 KB).', 'error')
  let raw: unknown
  try {
    raw = JSON.parse(await f.text())
  } catch {
    return toasts.push('That file isn’t valid JSON.', 'error')
  }
  const r = validateDashboardTheme(raw, null)
  if (!r.ok) return toasts.push(`Not imported: ${r.errors[0]}`, 'error')
  r.value.id = uniqueId(r.value.id)
  source.value = null
  draft.value = r.value
  toasts.push(`Loaded “${r.value.name}”. Save it to keep it.`, 'success')
}
async function apply() {
  if (!source.value || !applyTo.value) return
  await store.open(applyTo.value)
  store.beginEdit()
  store.setTheme(source.value.ref)
  if (await store.saveDraft()) toasts.push(`“${source.value.theme.name}” is now used on that dashboard`, 'success')
}

// ---------- preview ----------
const pick = (pred: (id: string) => boolean) => hass.entityList.find((e) => pred(e.entity_id))?.entity_id
const sample = computed<Dashboard>(() => {
  const light = pick((id) => domainOf(id) === 'light')
  const lights = hass.entityList.filter((e) => domainOf(e.entity_id) === 'light').slice(0, 4).map((e) => e.entity_id)
  const temps = hass.entityList.filter((e) => e.attributes.device_class === 'temperature' && domainOf(e.entity_id) === 'sensor').slice(0, 2).map((e) => e.entity_id)
  const gauge = pick((id) => /power|co2/.test(id) && domainOf(id) === 'sensor') ?? temps[0]
  const sw = pick((id) => domainOf(id) === 'switch') ?? light
  const climate = pick((id) => domainOf(id) === 'climate')
  const cards: Dashboard['sections'][number]['cards'] = []
  if (temps[0]) cards.push({ id: 'p-text', type: 'value-text', w: 2, options: { template: `It’s {{ state(${temps[0]}) | round(1) }}° in here right now.`, size: 'm' } })
  if (climate) cards.push({ id: 'p-climate', type: 'tile', w: 2, entity: climate })
  if (light) cards.push({ id: 'p-tile', type: 'tile', entity: light }, { id: 'p-slider', type: 'slider', entity: light, title: 'Brightness' })
  if (sw) cards.push({ id: 'p-toggle', type: 'toggle', entity: sw })
  if (gauge) cards.push({ id: 'p-gauge', type: 'gauge', entity: gauge })
  if (temps.length) cards.push({ id: 'p-chart', type: 'chart', w: 2, entities: temps, options: { hours: 24 } })
  if (lights.length) cards.push({ id: 'p-list', type: 'list', entities: lights, title: 'Lights', h: 2 })
  if (lights.length) cards.push({ id: 'p-buttons', type: 'button-row', w: 2, title: 'Scenes', actions: [{ label: 'All on', icon: 'bulb', service: 'light.turn_on', target: { entity_id: lights } }, { label: 'All off', icon: 'power', service: 'light.turn_off', target: { entity_id: lights } }] })
  return { format: 1, id: 'preview', title: 'Preview', sections: [{ id: 'preview', title: 'Living room', columns: 4, cards }] }
})
watch(
  () => store.list,
  (l) => {
    if (!applyTo.value && l.length) applyTo.value = l[0]!.dashboard_id
  },
  { immediate: true },
)
const imageFor = (t: ThemeEntry) => (t.theme.background?.kind === 'image' ? store.resolveAsset(t.theme.background.asset) : null)
</script>

<template>
  <div class="view">
    <header class="top">
      <div>
        <RouterLink to="/" class="back"><Icon name="chevron" :size="16" class="flip" /> Dashboards</RouterLink>
        <h1>Dashboard themes</h1>
        <p class="lead">Fine-grained looks for individual dashboards, separate from the app’s light and dark theme. Themes are pure data: colors, sizes and choices from fixed lists. They can’t run code or load anything.</p>
      </div>
      <div class="top-acts">
        <button class="btn btn-small" type="button" @click="startFromApp"><Icon name="plus" :size="16" /> New from app theme</button>
        <button class="btn btn-small btn-ghost" type="button" @click="fileInput?.click()"><Icon name="upload" :size="16" /> Import</button>
        <RouterLink class="btn btn-small btn-ghost" to="/plugins?browse=theme"><Icon name="package" :size="16" /> Theme packs</RouterLink>
        <input ref="fileInput" type="file" accept="application/json,.json" class="visually-hidden" @change="importTheme" />
      </div>
    </header>

    <div class="shelf" role="list" aria-label="Themes">
      <button v-for="t in store.themes" :key="t.ref" role="listitem" class="shelf-item" :class="{ on: source?.ref === t.ref }" type="button" @click="select(t)">
        <ThemeSwatch :theme="t.theme" :image="imageFor(t)" />
        <span class="sn">{{ t.theme.name }}</span>
        <span class="ss">{{ t.source === 'pack' ? t.pack_name : 'Yours' }}</span>
      </button>
      <div v-if="!source && draft" class="shelf-item on unsaved">
        <ThemeSwatch :theme="draft" />
        <span class="sn">{{ draft.name }}</span>
        <span class="ss">Not saved yet</span>
      </div>
    </div>

    <div v-if="draft" class="workspace">
      <aside class="panel" aria-label="Theme settings">
        <div v-if="readonly" class="ro">
          <Icon name="shield" :size="18" />
          <span>From the <strong>{{ source?.pack_name }}</strong> theme pack, so it can’t be changed here.</span>
          <button class="btn btn-small btn-primary" type="button" @click="duplicate">Duplicate to edit</button>
        </div>
        <fieldset :disabled="readonly">
          <details open>
            <summary>Basics</summary>
            <label class="field"><span>Name</span><input class="input" :value="draft.name" maxlength="48" @change="(e) => set((t) => (t.name = (e.target as HTMLInputElement).value))" /></label>
            <label class="field"><span>Description</span><input class="input" :value="draft.description ?? ''" maxlength="120" @change="(e) => set((t) => (t.description = (e.target as HTMLInputElement).value || undefined))" /></label>
            <div class="field">
              <span id="te-scheme">Built for</span>
              <div class="seg" role="radiogroup" aria-labelledby="te-scheme">
                <button v-for="s in ['light', 'dark'] as const" :key="s" type="button" role="radio" :aria-checked="draft.scheme === s" :class="{ on: draft.scheme === s }" @click="set((t) => (t.scheme = s))">{{ s === 'light' ? 'Light' : 'Dark' }}</button>
              </div>
            </div>
          </details>

          <details open>
            <summary>Colors</summary>
            <div v-for="g in PALETTE_GROUPS" :key="g.title" class="cgroup">
              <h3>{{ g.title }}</h3>
              <div class="swatches">
                <label v-for="k in g.keys" :key="k" class="sw">
                  <input type="color" :value="draft.palette[k]" :aria-label="LABELS[k]" @input="(e) => setPalette(k, (e.target as HTMLInputElement).value)" />
                  <span>{{ LABELS[k] }}</span>
                </label>
              </div>
            </div>
            <ul class="ratios">
              <li v-for="[fg, bg, min] in ([['ink', 'bg', 4.5], ['ink', 'surface', 4.5], ['ink-muted', 'surface', 3], ['accent-ink', 'accent', 4.5]] as const)" :key="fg + bg" :class="{ bad: (ratio(fg, bg) ?? 0) < min }">
                <span class="chip" :style="{ background: draft.palette[bg], color: draft.palette[fg] }">Aa</span>
                {{ LABELS[fg] }} on {{ LABELS[bg]!.toLowerCase() }}: {{ ratio(fg, bg)?.toFixed(1) }}:1
                <strong v-if="(ratio(fg, bg) ?? 0) < min">needs {{ min }}:1</strong>
              </li>
            </ul>
          </details>

          <details>
            <summary>Device states</summary>
            <div class="swatches">
              <label v-for="k in STATE_KEYS" :key="k" class="sw">
                <input type="color" :value="draft.states?.[k] ?? draft.palette[`state-${k}`] ?? draft.palette.accent" :aria-label="LABELS[k]" @input="(e) => setState(k, (e.target as HTMLInputElement).value)" />
                <span>{{ LABELS[k] }}</span>
              </label>
            </div>
          </details>

          <details open>
            <summary>Type</summary>
            <div class="row2">
              <label class="field"><span>Headings</span>
                <select class="input" :value="draft.type?.display ?? 'bricolage'" @change="(e) => set((t) => (t.type = { ...(t.type ?? {}), display: (e.target as HTMLSelectElement).value as (typeof FONT_CHOICES)[number] }))">
                  <option v-for="f in FONT_CHOICES" :key="f" :value="f">{{ { bricolage: 'Bricolage', hyperlegible: 'Hyperlegible', system: 'System', serif: 'Serif' }[f] }}</option>
                </select>
              </label>
              <label class="field"><span>Text</span>
                <select class="input" :value="draft.type?.body ?? 'hyperlegible'" @change="(e) => set((t) => (t.type = { ...(t.type ?? {}), body: (e.target as HTMLSelectElement).value as (typeof FONT_CHOICES)[number] }))">
                  <option v-for="f in FONT_CHOICES" :key="f" :value="f">{{ { bricolage: 'Bricolage', hyperlegible: 'Hyperlegible', system: 'System', serif: 'Serif' }[f] }}</option>
                </select>
              </label>
            </div>
            <label class="field"><span>Size {{ Math.round((draft.type?.scale ?? 1) * 100) }}%</span>
              <input class="range" type="range" min="0.875" max="1.35" step="0.025" :value="draft.type?.scale ?? 1" :style="{ '--pct': `${(((draft.type?.scale ?? 1) - 0.875) / 0.475) * 100}%` }" @input="(e) => set((t) => (t.type = { ...(t.type ?? {}), scale: Number((e.target as HTMLInputElement).value) }))" />
            </label>
            <label class="field"><span>Heading weight {{ draft.type?.display_weight ?? 650 }}</span>
              <input class="range" type="range" min="300" max="900" step="50" :value="draft.type?.display_weight ?? 650" :style="{ '--pct': `${(((draft.type?.display_weight ?? 650) - 300) / 600) * 100}%` }" @input="(e) => set((t) => (t.type = { ...(t.type ?? {}), display_weight: Number((e.target as HTMLInputElement).value) }))" />
            </label>
            <label class="check"><input type="checkbox" :checked="draft.type?.title_case === 'upper'" @change="(e) => set((t) => (t.type = { ...(t.type ?? {}), title_case: (e.target as HTMLInputElement).checked ? 'upper' : 'none' }))" /> Capitalise headings</label>
          </details>

          <details>
            <summary>Layout</summary>
            <div class="seg" role="radiogroup" aria-label="Density">
              <button v-for="d in DENSITY" :key="d" type="button" role="radio" :aria-checked="(draft.spacing?.density ?? 'comfortable') === d" :class="{ on: (draft.spacing?.density ?? 'comfortable') === d }" @click="set((t) => (t.spacing = { density: d }))">{{ d[0]!.toUpperCase() + d.slice(1) }}</button>
            </div>
            <label class="field"><span>Corner radius {{ draft.radius?.m ?? 16 }}px</span>
              <input class="range" type="range" min="0" max="40" :value="draft.radius?.m ?? 16" :style="{ '--pct': `${((draft.radius?.m ?? 16) / 40) * 100}%` }" @input="(e) => set((t) => { const m = Number((e.target as HTMLInputElement).value); t.radius = { s: Math.round(m / 2), m, l: Math.min(48, Math.round(m * 1.6)) } })" />
            </label>
            <div class="seg" role="radiogroup" aria-label="Elevation">
              <button v-for="(n, i) in ['Flat', 'Soft', 'Lifted']" :key="n" type="button" role="radio" :aria-checked="(draft.effects?.elevation ?? 1) === i" :class="{ on: (draft.effects?.elevation ?? 1) === i }" @click="set((t) => (t.effects = { ...(t.effects ?? {}), elevation: i }))">{{ n }}</button>
            </div>
          </details>

          <details>
            <summary>Cards</summary>
            <label class="field"><span>Style for</span>
              <select v-model="cardKey" class="input">
                <option value="default">Every card</option>
                <option v-for="c in CARD_TYPES" :key="c" :value="c">{{ CARD_INFO[c].title }} cards</option>
              </select>
            </label>
            <div class="swatches">
              <label class="sw"><input type="color" :value="cardStyle.surface ?? draft.palette.surface" aria-label="Card background" @input="(e) => setCard({ surface: (e.target as HTMLInputElement).value })" /><span>Background</span></label>
              <label class="sw"><input type="color" :value="cardStyle.ink ?? draft.palette.ink" aria-label="Card text" @input="(e) => setCard({ ink: (e.target as HTMLInputElement).value })" /><span>Text</span></label>
              <label class="sw"><input type="color" :value="(cardStyle.border ?? draft.palette.line ?? '#000000').slice(0, 7)" aria-label="Card border" @input="(e) => setCard({ border: (e.target as HTMLInputElement).value, border_width: cardStyle.border_width ?? 1 })" /><span>Border</span></label>
            </div>
            <label class="field"><span>Border width {{ cardStyle.border_width ?? 0 }}px</span>
              <input class="range" type="range" min="0" max="4" :value="cardStyle.border_width ?? 0" :style="{ '--pct': `${((cardStyle.border_width ?? 0) / 4) * 100}%` }" @input="(e) => setCard({ border_width: Number((e.target as HTMLInputElement).value) })" />
            </label>
            <label class="field"><span>Glass blur {{ cardStyle.blur ?? 0 }}px</span>
              <input class="range" type="range" min="0" max="24" :value="cardStyle.blur ?? 0" :style="{ '--pct': `${((cardStyle.blur ?? 0) / 24) * 100}%` }" @input="(e) => setCard({ blur: Number((e.target as HTMLInputElement).value) || undefined })" />
            </label>
            <div class="seg" role="radiogroup" aria-label="Card shadow">
              <button v-for="s in ['none', 'soft', 'lifted', 'glow']" :key="s" type="button" role="radio" :aria-checked="shadowName === s" :class="{ on: shadowName === s }" @click="shadowPreset(s)">{{ s[0]!.toUpperCase() + s.slice(1) }}</button>
            </div>
            <button class="btn btn-small btn-ghost" type="button" @click="set((t) => { if (t.cards) delete t.cards[cardKey]; })">Reset {{ cardKey === 'default' ? 'card style' : `${CARD_INFO[cardKey].title.toLowerCase()} style` }}</button>
          </details>

          <details open>
            <summary>Background</summary>
            <div class="seg" role="radiogroup" aria-label="Background">
              <button v-for="k in ['none', 'solid', 'gradient', 'image']" :key="k" type="button" role="radio" :aria-checked="bgKind === k" :class="{ on: bgKind === k }" :disabled="k === 'image' && !packImages.length" @click="setBgKind(k)">
                {{ { none: 'Page color', solid: 'Solid', gradient: 'Gradient', image: 'Image' }[k] }}
              </button>
            </div>
            <div v-if="draft.background?.kind === 'gradient'" class="grad">
              <label v-for="(s, i) in draft.background.stops" :key="i" class="sw">
                <input type="color" :value="s.color" :aria-label="`Gradient color ${i + 1}`" @input="(e) => set((t) => { if (t.background?.kind === 'gradient') t.background.stops[i]!.color = normalizeHex((e.target as HTMLInputElement).value, false)! })" />
              </label>
              <label class="field grow"><span>Angle {{ draft.background.angle }}°</span>
                <input class="range" type="range" min="0" max="360" :value="draft.background.angle" :style="{ '--pct': `${(draft.background.angle / 360) * 100}%` }" @input="(e) => set((t) => { if (t.background?.kind === 'gradient') t.background.angle = Number((e.target as HTMLInputElement).value) })" />
              </label>
            </div>
            <div v-if="draft.background?.kind === 'solid'" class="swatches">
              <label class="sw"><input type="color" :value="draft.background.color" aria-label="Background color" @input="(e) => set((t) => { if (t.background?.kind === 'solid') t.background.color = normalizeHex((e.target as HTMLInputElement).value, false)! })" /><span>Color</span></label>
            </div>
            <template v-if="draft.background?.kind === 'image'">
              <label class="field"><span>Image (from your installed theme packs)</span>
                <select class="input" :value="draft.background.asset" @change="(e) => set((t) => { if (t.background?.kind === 'image') t.background.asset = (e.target as HTMLSelectElement).value })">
                  <option v-for="img in packImages" :key="img.asset" :value="img.asset">{{ img.from }}</option>
                </select>
              </label>
              <label class="field"><span>Dim {{ Math.round(draft.background.dim * 100) }}% (keeps text readable)</span>
                <input class="range" type="range" min="0.35" max="0.9" step="0.05" :value="draft.background.dim" :style="{ '--pct': `${((draft.background.dim - 0.35) / 0.55) * 100}%` }" @input="(e) => set((t) => { if (t.background?.kind === 'image') t.background.dim = Number((e.target as HTMLInputElement).value) })" />
              </label>
            </template>
          </details>

          <details>
            <summary>Icons and motion</summary>
            <div class="seg" role="radiogroup" aria-label="Icon style">
              <button v-for="i in ICON_STYLES" :key="i" type="button" role="radio" :aria-checked="(draft.icons ?? 'outline') === i" :class="{ on: (draft.icons ?? 'outline') === i }" @click="set((t) => (t.icons = i))">{{ i[0]!.toUpperCase() + i.slice(1) }}</button>
            </div>
            <div class="seg" role="radiogroup" aria-label="Motion">
              <button v-for="m in MOTION" :key="m" type="button" role="radio" :aria-checked="(draft.motion ?? 'subtle') === m" :class="{ on: (draft.motion ?? 'subtle') === m }" @click="set((t) => (t.motion = m))">{{ m[0]!.toUpperCase() + m.slice(1) }}</button>
            </div>
            <label class="field"><span>Light glow {{ Math.round((draft.effects?.glow ?? 1) * 100) }}%</span>
              <input class="range" type="range" min="0" max="2" step="0.1" :value="draft.effects?.glow ?? 1" :style="{ '--pct': `${((draft.effects?.glow ?? 1) / 2) * 100}%` }" @input="(e) => set((t) => (t.effects = { ...(t.effects ?? {}), glow: Number((e.target as HTMLInputElement).value) }))" />
            </label>
          </details>
        </fieldset>

        <div v-if="errors.length" class="errors" role="alert">
          <strong>Fix before saving</strong>
          <ul><li v-for="e in errors.slice(0, 4)" :key="e">{{ e }}</li></ul>
        </div>
        <div class="foot">
          <button v-if="!readonly" class="btn btn-primary" type="button" :disabled="errors.length > 0" @click="save">Save theme</button>
          <button class="btn btn-ghost btn-small" type="button" @click="exportTheme"><Icon name="download" :size="15" /> Export</button>
          <button v-if="source?.source === 'user'" class="btn btn-ghost btn-small danger" type="button" @click="remove"><Icon name="trash" :size="15" /> Delete</button>
        </div>
        <div v-if="source" class="apply">
          <label class="field grow"><span>Use on</span>
            <select v-model="applyTo" class="input">
              <option v-for="d in store.list" :key="d.dashboard_id" :value="d.dashboard_id">{{ d.title }}</option>
            </select>
          </label>
          <button class="btn btn-small" type="button" @click="apply">Apply</button>
        </div>
      </aside>

      <section class="stage" aria-label="Live preview">
        <div class="frame">
          <DashboardCanvas :dashboard="sample" :theme="draft" preview :resolve-asset="store.resolveAsset">
            <template #before>
              <p class="pv-kicker">Live preview</p>
              <h2 class="pv-title">{{ draft.name }}</h2>
            </template>
          </DashboardCanvas>
        </div>
      </section>
    </div>
  </div>
</template>

<style scoped>
.view {
  max-width: 1440px;
}
.top {
  display: flex;
  justify-content: space-between;
  align-items: flex-end;
  gap: 20px;
  flex-wrap: wrap;
  margin-bottom: 22px;
}
.back {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--ink-muted);
  font-weight: 700;
  font-size: var(--t-s);
}
.flip {
  transform: rotate(180deg);
}
h1 {
  font-size: clamp(2rem, 4vw, 3rem);
  margin: 6px 0 8px;
}
.lead {
  max-width: 62ch;
  color: var(--ink-muted);
  line-height: 1.5;
}
.top-acts {
  display: flex;
  gap: 8px;
  flex-wrap: wrap;
}
.shelf {
  display: flex;
  gap: 12px;
  overflow-x: auto;
  padding: 4px 2px 14px;
  margin-bottom: 18px;
}
.shelf-item {
  flex: 0 0 150px;
  display: grid;
  gap: 2px;
  text-align: left;
  padding: 8px;
  border-radius: var(--radius-m);
  border: 2px solid transparent;
}
.shelf-item:hover {
  background: var(--surface-2);
}
.shelf-item.on {
  border-color: var(--accent);
  background: var(--accent-soft);
}
.unsaved {
  border-style: dashed;
}
.sn {
  font-weight: 700;
  margin-top: 6px;
  font-size: var(--t-s);
}
.ss {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.workspace {
  display: grid;
  grid-template-columns: minmax(300px, 380px) 1fr;
  gap: 24px;
  align-items: start;
}
.panel {
  display: grid;
  gap: 12px;
  padding: 16px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
}
fieldset {
  border: none;
  display: grid;
  gap: 4px;
  min-width: 0;
}
fieldset[disabled] {
  opacity: 0.55;
}
details {
  border-bottom: 1px solid var(--line);
  padding: 10px 2px 14px;
}
details[open] {
  display: grid;
  gap: 12px;
}
summary {
  cursor: pointer;
  font-weight: 700;
  font-family: var(--font-display);
  font-size: var(--t-l);
  list-style-position: outside;
}
.ro {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: 8px 10px;
  align-items: center;
  padding: 12px;
  border-radius: var(--radius-m);
  background: var(--surface-2);
  font-size: var(--t-s);
}
.ro .btn {
  grid-column: 1 / -1;
  justify-self: start;
}
.cgroup + .cgroup {
  margin-top: 8px;
}
.cgroup h3 {
  font-size: var(--t-s);
  color: var(--ink-muted);
  margin-bottom: 8px;
}
.swatches {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(54px, 1fr));
  gap: 10px 6px;
}
.sw {
  display: grid;
  justify-items: center;
  align-content: start;
  gap: 4px;
  min-width: 0;
  font-size: var(--t-xs);
  text-align: center;
  color: var(--ink-muted);
}
.sw input[type='color'] {
  width: 44px;
  height: 44px;
  border-radius: 50%;
  border: 2px solid var(--line);
  padding: 0;
  background: none;
  cursor: pointer;
}
.sw input[type='color']::-webkit-color-swatch-wrapper {
  padding: 3px;
}
.sw input[type='color']::-webkit-color-swatch {
  border: none;
  border-radius: 50%;
}
.ratios {
  list-style: none;
  display: grid;
  gap: 6px;
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.ratios li {
  display: flex;
  align-items: center;
  gap: 8px;
}
.ratios .bad {
  color: var(--danger);
}
.chip {
  display: grid;
  place-items: center;
  width: 30px;
  height: 22px;
  border-radius: 6px;
  font-weight: 700;
  font-size: 12px;
  box-shadow: inset 0 0 0 1px var(--line);
}
.seg {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  padding: 3px;
  border-radius: 99px;
  background: var(--surface-2);
}
.seg button {
  flex: 1;
  min-height: 34px;
  padding: 0 10px;
  border-radius: 99px;
  font-weight: 700;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.seg button.on {
  background: var(--surface);
  color: var(--ink);
  box-shadow: var(--elev-1);
}
.seg button[disabled] {
  opacity: 0.4;
}
.row2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.check {
  display: flex;
  gap: 8px;
  align-items: center;
  font-size: var(--t-s);
}
.grad {
  display: flex;
  align-items: flex-end;
  gap: 10px;
}
.grow {
  flex: 1;
}
.errors {
  padding: 12px;
  border-radius: var(--radius-m);
  background: var(--danger-soft);
  color: var(--danger);
  font-size: var(--t-s);
}
.errors ul {
  margin: 6px 0 0 18px;
}
.foot {
  display: flex;
  gap: 8px;
  align-items: center;
  flex-wrap: wrap;
}
.foot .danger {
  color: var(--danger);
}
.apply {
  display: flex;
  gap: 8px;
  align-items: flex-end;
}
.stage {
  position: sticky;
  top: 16px;
  min-width: 0;
}
.frame {
  position: relative;
  border-radius: 22px;
  overflow: hidden;
  padding: 26px 24px 4px;
  min-height: 560px;
  box-shadow: var(--elev-2);
  border: 1px solid var(--line);
}
.frame :deep(.scope:not(.themed)) {
  background: var(--bg);
}
.pv-kicker {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-weight: 700;
}
.pv-title {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  text-transform: var(--title-transform, none);
  letter-spacing: var(--tracking, 0);
  font-size: var(--t-3xl);
  margin: 2px 0 22px;
}
@media (max-width: 980px) {
  .workspace {
    grid-template-columns: 1fr;
  }
  .stage {
    position: static;
    order: -1;
  }
  /* A window onto the preview, not the whole sample dashboard, so the settings aren't a long scroll away. */
  .frame {
    min-height: 0;
    max-height: 55dvh;
    overflow: auto;
    overscroll-behavior: contain;
  }
}
@media (max-width: 760px) {
  .frame {
    padding: 18px 14px 4px;
  }
}
</style>
