<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Sheet from '@/components/Sheet.vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { domainOf, entityName } from '@/utils/entity'
import { CARD_TYPES, type Card, type CardAction, type CardType } from './types'
import { CARD_INFO, cardBlurb, cardTitle, GAUGE_DOMAINS, IMAGE_DOMAINS, TOGGLE_DOMAINS, defaultSize, isSensitiveService, parseTemplate, renderTemplate, validateDashboard } from './model'
import { contrast, normalizeHex } from './theme'
import CardExtras from './CardExtras.vue'
import HomeCardFields from './HomeCardFields.vue'
import { MAX_CHIP_LEN } from './model'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { useDashboards } from './store'
import type { ArtworkEntry } from './types'
import { MAP_DOMAINS } from './map'
import type { CodeCard } from '@/codecards/model'
import { pageKey, type PluginPage } from '@/plugin-ui/types'
import { aroundLink, common, locale, readerLanguage, slotted, t as tr } from '@/i18n'

const props = defineProps<{ open: boolean; card: Card | null; takenIds: string[] }>()
// The code shown in the live-values hint, by its slot in the translated sentence.
const HINT_CODE: Record<string, string> = {
  state: '{{ state(sensor.id) }}',
  attr: '{{ attr(light.id, brightness) }}',
  name: '{{ name(sensor.id) }}',
  round: '| round(1)',
  upper: '| upper',
  lower: '| lower',
  title: '| title',
}
const newTitle = (type: CardType) => tr('cs.new', { type: locale.value === 'en' ? cardTitle(type).toLowerCase() : cardTitle(type) })
const emit = defineEmits<{ close: []; save: [card: Card] }>()
const hass = useHass()

const draft = ref<Card | null>(null)
const step = ref<'type' | 'form'>('type')
const query = ref('')

watch(
  () => [props.open, props.card] as const,
  ([open, card]) => {
    if (!open) return
    query.value = ''
    if (card) {
      draft.value = JSON.parse(JSON.stringify(card)) as Card
      step.value = 'form'
    } else {
      draft.value = null
      step.value = 'type'
    }
  },
  { immediate: true },
)

function pickType(t: CardType) {
  let id = 'card'
  for (let i = 1; ; i++) if (!props.takenIds.includes((id = `card-${i}`))) break
  const c: Card = { id, type: t, ...defaultSize(t) }
  if (t === 'value-text') c.options = { template: 'It’s {{ state(sensor.outdoor_temperature) | round(0) }}° outside.', size: 'm' }
  if (t === 'button-row') c.actions = []
  if (t === 'chart') c.options = { hours: 24 }
  if (t === 'glance' || t === 'logbook') c.entities = []
  if (t === 'markdown') c.options = { text: '## Good evening\nIt’s **{{ state(sensor.outdoor_temperature) | round(0) }}°** outside.' }
  if (t === 'area') c.options = { area: hass.areas[0]?.area_id ?? 'living_room' }
  if (t === 'statistic') c.options = { stat: 'mean', hours: 24 }
  if (t === 'logbook') c.options = { hours: 24, limit: 12 }
  if (t === 'alarm-panel') c.options = { modes: ['home', 'away'] }
  if (t === 'weather') c.options = { forecast: 'daily', days: 5 }
  // A home-mode select if there is one; else the scenes are picked by hand.
  if (t === 'mood') {
    const sel = hass.entityList.find((e) => e.entity_id === 'select.home_mode') ?? hass.entityList.find((e) => ['select', 'input_select'].includes(domainOf(e.entity_id)))
    if (sel) c.entity = sel.entity_id
  }
  // Everyone and every zone, to start with.
  if (t === 'map') c.entities = hass.entityList.map((e) => e.entity_id).filter((id) => ['person', 'zone'].includes(domainOf(id))).slice(0, 24)
  // Every calendar, to start with.
  if (t === 'calendar' || t === 'coming-up') {
    c.entities = hass.entityList.map((e) => e.entity_id).filter((id) => domainOf(id) === 'calendar').slice(0, 24)
    c.options = t === 'calendar' ? { view: 'week' } : { months: 6 }
    markSeen('calendar-cards')
  }
  draft.value = c
  step.value = 'form'
}

const allowed = computed<string[] | null>(() => {
  switch (draft.value?.type) {
    case 'toggle':
      return TOGGLE_DOMAINS
    case 'gauge':
      return GAUGE_DOMAINS
    case 'image':
      return IMAGE_DOMAINS
    case 'slider':
      return ['light', 'cover', 'climate', 'media_player', 'number', 'input_number']
    case 'chart':
      return ['sensor', 'number', 'input_number']
    case 'statistic':
      return GAUGE_DOMAINS
    case 'weather':
      return ['weather']
    case 'alarm-panel':
      return ['alarm_control_panel']
    case 'map':
      return MAP_DOMAINS
    case 'calendar':
    case 'coming-up':
      return ['calendar']
    default:
      return null
  }
})
const candidates = computed(() => {
  const q = query.value.trim().toLowerCase()
  return hass.entityList
    .filter((e) => !allowed.value || allowed.value.includes(domainOf(e.entity_id)))
    .filter((e) => !q || `${entityName(e)} ${e.entity_id}`.toLowerCase().includes(q))
    .slice(0, 60)
})
const needs = computed(() => (draft.value ? CARD_INFO[draft.value.type].needs : 'entity'))
// Buttons work without a device (navigate, call) but can show and toggle one.
const picksOne = computed(() => needs.value === 'entity' || draft.value?.type === 'button')
// An image card showing theme-pack artwork needs no device either.
const deviceOptional = computed(() => needs.value === 'none' || (draft.value?.type === 'image' && !!draft.value.options?.asset))
function pickOne(id: string) {
  const d = draft.value!
  if (deviceOptional.value && d.entity === id) delete d.entity
  else Object.assign(d, { entity: id }, defaultSize(d.type, id))
}

function toggleEntity(id: string) {
  const d = draft.value!
  const list = new Set(d.entities ?? [])
  if (list.has(id)) list.delete(id)
  else if (list.size < (d.type === 'chart' ? 6 : 24)) list.add(id)
  d.entities = [...list]
}

// ---- options ----
const opt = computed(() => (draft.value!.options ??= {}))

// ---- image cards: artwork from installed theme packs ----
const dashboards = useDashboards()
const artwork = ref<ArtworkEntry[] | null>(null)
async function loadArtwork() {
  if (!artwork.value) artwork.value = await dashboards.listArtwork()
}
const artRef = (a: ArtworkEntry) => `asset:${a.asset_id}`
/** A thumbnail: the blob: URL of the re-encoded image, once it has come. */
const thumb = (a: ArtworkEntry) => dashboards.resolveAsset(artRef(a))
function setArtwork(a: ArtworkEntry | null) {
  const o = opt.value
  if (a) o.asset = artRef(a)
  else {
    delete o.asset
    delete o.layout
    delete o.subtitle
  }
}
/** A poster's chip; cleared rather than kept empty. */
function setChip(text: string) {
  const o = opt.value
  if (text.trim()) o.chip = text.trim()
  else delete o.chip
}
const templateError = computed(() => {
  const t = draft.value?.options?.template
  if (draft.value?.type !== 'value-text' || t === undefined) return ''
  try {
    parseTemplate(t)
    return ''
  } catch (e) {
    return (e as Error).message
  }
})
const templatePreview = computed(() => (draft.value?.options?.template ? renderTemplate(draft.value.options.template, hass.entities) : ''))

// ---- actions ----
const services = computed(() => Object.entries(hass.services).flatMap(([d, svcs]) => Object.keys(svcs).map((s) => `${d}.${s}`)).sort())
function addAction() {
  const d = draft.value!
  const first = d.entity ?? hass.entityList.find((e) => domainOf(e.entity_id) === 'light')?.entity_id ?? ''
  const a: CardAction = { label: common('action.turn_off') ?? 'Turn off', icon: 'power', service: `${first ? domainOf(first) : 'light'}.turn_off`, target: { entity_id: first ? [first] : [] } }
  d.actions = [...(d.actions ?? []), a]
}
function setService(a: CardAction, s: string) {
  a.service = s
  if (isSensitiveService(s)) a.confirm = true
}
/** A line under the label on big tiles; cleared rather than kept empty. */
function setSubtitle(a: CardAction, text: string) {
  if (text.trim()) a.subtitle = text
  else delete a.subtitle
}
function setTargets(a: CardAction, ev: Event) {
  a.target.entity_id = [...(ev.target as HTMLSelectElement).selectedOptions].map((o) => o.value).slice(0, 24)
}

// ---- style override ----
const style = computed(() => draft.value?.theme_overrides?.card ?? {})
function setStyle(key: 'surface' | 'ink', value: string) {
  const d = draft.value!
  const v = normalizeHex(value, false)
  d.theme_overrides = { ...(d.theme_overrides ?? {}), card: { ...(d.theme_overrides?.card ?? {}) } }
  if (v) d.theme_overrides.card![key] = v
  else delete d.theme_overrides.card![key]
  if (!Object.keys(d.theme_overrides.card!).length) delete d.theme_overrides.card
  if (!Object.keys(d.theme_overrides).length) delete d.theme_overrides
}
const styleContrast = computed(() => {
  const s = style.value
  return s.surface && s.ink ? contrast(s.ink, s.surface) : null
})

// ---- code cards: the stored ones to pick from, and the config handed to one ----
const codeCards = ref<CodeCard[] | null>(null)
const codeCardsError = ref('')
const pluginPages = ref<PluginPage[]>([])
const pluginPagesError = ref('')
async function loadPluginPages() {
  try { pluginPages.value = (await hass.conn!.sendMessagePromise<PluginPage[]>({type:'runewatt/plugin_ui/list',language:readerLanguage.value})).filter(p => p.placements.includes('card')) }
  catch(e) { pluginPagesError.value = String(e) }
}
function choosePluginPage(key: string) {
  const p = pluginPages.value.find(p => pageKey(p) === key)
  if (!p || !draft.value) return
  draft.value.options = {plugin_id:p.plugin_id,page_id:p.id}
  draft.value.entity = p.entity_id ?? undefined
  draft.value.title = p.title
}
async function loadCodeCards() {
  if (codeCards.value || hass.mode !== 'live' || !hass.conn) return
  try {
    codeCards.value = (await hass.conn.sendMessagePromise<CodeCard[]>({ type: 'runewatt/code_cards/list' })).sort((a, b) => a.name.localeCompare(b.name))
  } catch (e) {
    codeCardsError.value = e instanceof Error ? e.message : String(e)
  }
}
watch(
  () => draft.value?.type,
  (t) => {
    if (t === 'code') void loadCodeCards()
    if (t === 'image') void loadArtwork()
    if (t === 'plugin') void loadPluginPages()
  },
  { immediate: true },
)
const configText = ref('')
const configError = ref('')
watch(
  () => draft.value?.id,
  () => {
    const c = draft.value?.options?.config
    configText.value = c ? JSON.stringify(c, null, 2) : ''
    configError.value = ''
  },
  { immediate: true },
)
function setConfig(text: string) {
  configText.value = text
  const o = draft.value!.options ??= {}
  if (!text.trim()) {
    delete o.config
    configError.value = ''
    return
  }
  try {
    const v = JSON.parse(text) as unknown
    if (typeof v !== 'object' || !v || Array.isArray(v)) throw new Error(tr('cs.must_object'))
    o.config = v as Record<string, unknown>
    configError.value = ''
  } catch (e) {
    configError.value = (e as Error).message
  }
}

const errors = computed(() => {
  if (!draft.value) return []
  if (configError.value && draft.value.type === 'code') return [`config: ${configError.value}`]
  const r = validateDashboard({ format: 1, id: 'check', title: 'Check', sections: [{ id: 's', cards: [draft.value] }] })
  return r.ok ? [] : r.errors.map((e) => e.replace(/^sections\[0\]\.cards\[0\]\.?/, '') || e)
})

function save() {
  if (!draft.value || errors.value.length) return
  const c = draft.value
  if (c.title === '') delete c.title
  if (c.options?.subtitle === '') delete c.options.subtitle
  if (c.options && !Object.keys(c.options).length) delete c.options
  emit('save', c)
}
</script>

<template>
  <Sheet :open="open" labelledby="card-sheet-title" width="560px" @close="emit('close')">
    <div class="sheet">
      <div class="sheet-header">
        <h2 id="card-sheet-title">{{ card ? tr('cs.edit') : step === 'type' ? tr('cs.add') : newTitle(draft!.type) }}</h2>
        <button class="icon-btn" type="button" :aria-label="tr('dr.close')" @click="emit('close')"><Icon name="close" /></button>
      </div>

      <div v-if="step === 'type'" class="types">
        <button v-for="t in CARD_TYPES" :key="t" class="type" type="button" @click="pickType(t)">
          <span class="ti"><Icon :name="CARD_INFO[t].icon" :size="22" /></span>
          <span class="tn">{{ cardTitle(t) }}<NewPip v-if="t === 'calendar' || t === 'coming-up'" id="calendar-cards" /><NewPip v-if="t === 'climate' || t === 'mood'" id="home-cards" /></span>
          <span class="tb">{{ cardBlurb(t) }}</span>
        </button>
      </div>

      <form v-else-if="draft" class="form" @submit.prevent="save">
        <label class="field">
          <span>{{ tr('cs.title') }}</span>
          <input v-model="draft.title" class="input" maxlength="60" :placeholder="needs === 'entity' ? tr('cs.title_device') : tr('cs.optional')" />
        </label>

        <div v-if="picksOne || needs === 'entities'" class="field">
          <span>{{ picksOne ? (deviceOptional ? tr('cs.device_opt') : tr('cs.device')) : tr('cs.devices', { count: draft.entities?.length ?? 0 }) }}</span>
          <input v-model="query" class="input" type="search" :placeholder="tr('cs.search')" :aria-label="tr('cs.search_label')" />
          <ul class="picker" role="listbox" :aria-multiselectable="!picksOne">
            <li v-for="e in candidates" :key="e.entity_id">
              <button
                type="button"
                role="option"
                :aria-selected="picksOne ? draft.entity === e.entity_id : (draft.entities ?? []).includes(e.entity_id)"
                :class="{ picked: picksOne ? draft.entity === e.entity_id : (draft.entities ?? []).includes(e.entity_id) }"
                @click="picksOne ? pickOne(e.entity_id) : toggleEntity(e.entity_id)"
              >
                <span class="pn">{{ entityName(e) }}</span>
                <span class="pid">{{ e.entity_id }}</span>
                <Icon v-if="picksOne ? draft.entity === e.entity_id : (draft.entities ?? []).includes(e.entity_id)" name="check" :size="16" />
              </button>
            </li>
            <li v-if="!candidates.length" class="none">{{ tr('cs.no_match') }}</li>
          </ul>
        </div>

        <div class="row2">
          <label class="field">
            <span>{{ tr('cs.width') }}</span>
            <select v-model.number="draft.w" class="input">
              <option v-for="n in 12" :key="n" :value="n">{{ tr('ds.n_columns', { count: n }) }}</option>
            </select>
          </label>
          <label class="field">
            <span>{{ tr('cs.height') }}</span>
            <select v-model.number="draft.h" class="input">
              <option v-for="n in 6" :key="n" :value="n">{{ tr('cs.n_rows', { count: n }) }}</option>
            </select>
          </label>
        </div>

        <template v-if="draft.type === 'slider'">
          <label class="field">
            <span>{{ tr('cs.controls') }}</span>
            <select v-model="opt.attribute" class="input">
              <option :value="undefined">{{ tr('cs.auto') }}</option>
              <option value="brightness">{{ tr('cs.brightness') }}</option>
              <option value="position">{{ tr('cs.position') }}</option>
              <option value="temperature">{{ tr('cs.target_temp') }}</option>
              <option value="volume">{{ tr('cs.volume') }}</option>
              <option value="value">{{ tr('cs.value') }}</option>
            </select>
          </label>
        </template>

        <template v-if="draft.type === 'gauge'">
          <div class="row3">
            <label class="field"><span>{{ tr('cs.min') }}</span><input v-model.number="opt.min" class="input" type="number" /></label>
            <label class="field"><span>{{ tr('cs.max') }}</span><input v-model.number="opt.max" class="input" type="number" /></label>
            <label class="field"><span>{{ tr('cs.unit') }}</span><input v-model="opt.unit" class="input" maxlength="8" /></label>
          </div>
        </template>

        <template v-if="draft.type === 'image'">
          <div class="field">
            <span id="cs-art-label">{{ tr('cs.picture') }}<NewPip id="pack-artwork-cards" /></span>
            <div class="art" role="radiogroup" v-roving.manual aria-labelledby="cs-art-label">
              <button type="button" role="radio" class="art-pick" :class="{ picked: !opt.asset }" :aria-checked="!opt.asset" @click="setArtwork(null)">
                <span class="art-thumb none-thumb"><Icon name="image" :size="22" /></span>
                <span class="art-name">{{ tr('cs.device_picture') }}</span>
              </button>
              <button
                v-for="a in artwork ?? []"
                :key="a.asset_id"
                type="button"
                role="radio"
                class="art-pick"
                :class="{ picked: opt.asset === artRef(a) }"
                :aria-checked="opt.asset === artRef(a)"
                @click="setArtwork(a), markSeen('pack-artwork-cards')"
              >
                <span class="art-thumb"><img v-if="thumb(a)" :src="thumb(a)!" alt="" /></span>
                <span class="art-name">{{ a.pack_name }}</span>
              </button>
            </div>
            <p v-if="artwork && !artwork.length" class="hint">{{ tr('cs.no_artwork') }}</p>
          </div>
          <div class="row2">
            <label class="field">
              <span>{{ tr('cs.layout') }}</span>
              <select v-model="opt.layout" class="input">
                <option :value="undefined">{{ tr('cs.layout_photo') }}</option>
                <option value="hero">{{ tr('cs.layout_hero') }}</option>
                <option value="poster">{{ tr('cs.layout_poster') }}</option>
              </select>
            </label>
            <label class="field">
              <span>{{ tr('cs.subtitle') }}</span>
              <input v-model="opt.subtitle" class="input" maxlength="80" :placeholder="tr('cs.optional')" />
            </label>
          </div>
          <label v-if="opt.layout === 'poster'" class="field">
            <span>{{ tr('cs.chip') }}</span>
            <input :value="opt.chip ?? ''" class="input" :maxlength="MAX_CHIP_LEN" :placeholder="tr('cs.optional')" @change="(e) => setChip((e.target as HTMLInputElement).value)" />
          </label>
        </template>

        <label v-if="draft.type === 'image' && !opt.asset && draft.entity && domainOf(draft.entity) === 'camera'" class="field">
          <span>{{ tr('cs.camera') }}</span>
          <select v-model="opt.camera_view" class="input">
            <option :value="undefined">{{ tr('cs.snapshot') }}</option>
            <option value="live">{{ tr('cs.live') }}</option>
          </select>
        </label>

        <label v-if="draft.type === 'chart'" class="field">
          <span>{{ tr('cs.span') }}</span>
          <select v-model.number="opt.hours" class="input">
            <option :value="6">{{ tr('cs.hours', { count: 6 }) }}</option>
            <option :value="24">{{ tr('cs.hours', { count: 24 }) }}</option>
            <option :value="72">{{ tr('cs.days', { count: 3 }) }}</option>
            <option :value="168">{{ tr('cs.week') }}</option>
          </select>
        </label>

        <template v-if="draft.type === 'value-text'">
          <label class="field">
            <span>{{ tr('cs.text') }}</span>
            <textarea v-model="opt.template" class="input area" rows="3" maxlength="500" spellcheck="false" :aria-invalid="!!templateError" aria-describedby="cs-template-msg"></textarea>
          </label>
          <p class="hint">
            <template v-for="(p, i) in slotted(tr('cs.insert_hint'))" :key="i"
              ><code v-if="p.slot && HINT_CODE[p.slot]">{{ HINT_CODE[p.slot] }}</code
              ><template v-else>{{ p.text }}</template></template
            >
          </p>
          <p v-if="templateError" id="cs-template-msg" class="err" role="alert">{{ templateError }}</p>
          <p v-else id="cs-template-msg" class="preview">“{{ templatePreview }}”</p>
          <label class="field">
            <span>{{ tr('cs.size') }}</span>
            <select v-model="opt.size" class="input">
              <option value="s">{{ tr('cs.small') }}</option>
              <option value="m">{{ tr('cs.medium') }}</option>
              <option value="l">{{ tr('cs.large') }}</option>
            </select>
          </label>
        </template>

        <template v-if="draft.type === 'plugin'">
          <label class="field"><span>{{ tr('pu.card_field') }}</span><select class="input" :value="`${opt.plugin_id ?? ''}/${opt.page_id ?? ''}/${draft.entity ?? ''}`" @change="choosePluginPage(($event.target as HTMLSelectElement).value)"><option value="//" disabled>{{ tr('pu.card_choose') }}</option><option v-for="p in pluginPages" :key="pageKey(p)" :value="pageKey(p)">{{ p.title }} · {{ p.entity_id ? hass.entities[p.entity_id]?.attributes.friendly_name ?? p.entity_id : p.plugin_name }}</option></select></label>
          <p v-if="pluginPagesError" role="alert">{{ pluginPagesError }}</p><p v-else-if="!pluginPages.length" class="hint">{{ tr('pu.card_none') }}</p>
        </template>
        <template v-if="draft.type === 'code'">
          <label class="field">
            <span>{{ tr('ct.code') }}</span>
            <select v-model="opt.card" class="input" data-testid="code-card-pick">
              <option :value="undefined" disabled>{{ tr('cs.pick_one') }}</option>
              <option v-if="opt.card && !codeCards?.some((c) => c.id === opt.card)" :value="opt.card">{{ tr('cs.missing', { id: opt.card }) }}</option>
              <option v-for="c in codeCards ?? []" :key="c.id" :value="c.id">{{ c.name }}</option>
            </select>
          </label>
          <p v-if="hass.mode !== 'live'" class="hint">{{ tr('cs.demo_code') }}</p>
          <p v-else-if="codeCardsError" class="err">{{ codeCardsError }}</p>
          <p v-else-if="codeCards && !codeCards.length" class="hint">
            {{ aroundLink(tr('cs.no_code'))[0] }}<RouterLink to="/settings/code-cards">{{ tr('nav.settings') }} › {{ tr('settings.page.code_cards') }}</RouterLink
            >{{ aroundLink(tr('cs.no_code'))[1] }}
          </p>
          <label class="field">
            <span>{{ tr('cs.config') }}</span>
            <textarea :value="configText" class="input area" rows="3" spellcheck="false" placeholder='{"room": "kitchen"}' @input="setConfig(($event.target as HTMLTextAreaElement).value)"></textarea>
          </label>
          <p class="hint">{{ aroundLink(tr('cs.config_hint'), 'code')[0] }}<code>rw.config</code>{{ aroundLink(tr('cs.config_hint'), 'code')[1] }}</p>
        </template>

        <template v-if="draft.type === 'button-row'">
          <label class="field">
            <span>{{ tr('cs.layout') }}<NewPip id="scene-tiles" /></span>
            <select v-model="opt.layout" class="input" @change="markSeen('scene-tiles')">
              <option :value="undefined">{{ tr('cs.layout_theme') }}</option>
              <option value="chips">{{ tr('cs.layout_chips') }}</option>
              <option value="tiles">{{ tr('cs.layout_tiles') }}</option>
            </select>
          </label>
          <div class="field">
            <span>{{ tr('ct.button-row') }}</span>
            <div v-for="(a, i) in draft.actions ?? []" :key="i" class="action">
              <input v-model="a.label" class="input" maxlength="40" :aria-label="tr('cs.button_label')" />
              <input :value="a.subtitle ?? ''" class="input" maxlength="40" :aria-label="tr('cs.button_subtitle')" :placeholder="tr('cs.button_subtitle')" @input="setSubtitle(a, ($event.target as HTMLInputElement).value)" />
              <select :value="a.service" class="input" :aria-label="tr('cs.service')" @change="(e) => setService(a, (e.target as HTMLSelectElement).value)">
                <option v-if="!services.includes(a.service)" :value="a.service">{{ a.service }}</option>
                <option v-for="s in services" :key="s" :value="s">{{ s }}{{ isSensitiveService(s) ? ` ${tr('nd.asks_first')}` : '' }}</option>
              </select>
              <select multiple class="input targets" :aria-label="tr('cs.targets')" @change="(e) => setTargets(a, e)">
                <option v-for="e in hass.entityList.filter((x) => domainOf(x.entity_id) === a.service.split('.')[0])" :key="e.entity_id" :value="e.entity_id" :selected="a.target.entity_id.includes(e.entity_id)">
                  {{ entityName(e) }}
                </option>
              </select>
              <label class="check">
                <input v-model="a.confirm" type="checkbox" :disabled="isSensitiveService(a.service)" />
                {{ isSensitiveService(a.service) ? tr('cs.ask_required') : tr('cs.ask') }}
              </label>
              <button class="btn btn-ghost btn-small" type="button" @click="draft.actions!.splice(i, 1)"><Icon name="trash" :size="15" /> {{ tr('ap.remove') }}</button>
            </div>
            <button class="btn btn-small" type="button" :disabled="(draft.actions?.length ?? 0) >= 8" @click="addAction"><Icon name="plus" :size="15" /> {{ tr('cs.add_button') }}</button>
          </div>
        </template>

        <HomeCardFields v-if="draft.type === 'climate' || draft.type === 'mood'" :card="draft" />

        <CardExtras :card="draft" />

        <details class="look">
          <summary>{{ tr('cs.colors') }}</summary>
          <p class="hint">{{ tr('cs.colors_hint') }}</p>
          <div class="row2">
            <label class="field color">
              <span>{{ tr('cs.background') }}</span>
              <span class="cpair">
                <input type="color" :value="style.surface ?? '#ffffff'" :aria-label="tr('cs.bg_color')" @input="(e) => setStyle('surface', (e.target as HTMLInputElement).value)" />
                <button v-if="style.surface" type="button" class="btn btn-ghost btn-small" @click="setStyle('surface', '')">{{ tr('gen.reset') }}</button>
              </span>
            </label>
            <label class="field color">
              <span>{{ tr('cs.text') }}</span>
              <span class="cpair">
                <input type="color" :value="style.ink ?? '#111111'" :aria-label="tr('cs.text_color')" @input="(e) => setStyle('ink', (e.target as HTMLInputElement).value)" />
                <button v-if="style.ink" type="button" class="btn btn-ghost btn-small" @click="setStyle('ink', '')">{{ tr('gen.reset') }}</button>
              </span>
            </label>
          </div>
          <p v-if="styleContrast !== null" :class="styleContrast >= 4.5 ? 'ok' : 'err'">{{ tr(styleContrast >= 4.5 ? 'cs.contrast' : 'cs.contrast_low', { ratio: styleContrast.toLocaleString(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 }) }) }}</p>
        </details>

        <p v-if="errors.length" class="err" role="alert">{{ errors[0] }}</p>
        <div class="foot">
          <button v-if="!card" class="btn btn-ghost" type="button" @click="step = 'type'">{{ tr('cs.change_type') }}</button>
          <span class="grow"></span>
          <button class="btn btn-ghost" type="button" @click="emit('close')">{{ tr('gen.cancel') }}</button>
          <button class="btn btn-primary" type="submit" :disabled="errors.length > 0">{{ card ? tr('cs.update') : tr('ds.add_card') }}</button>
        </div>
      </form>
    </div>
  </Sheet>
</template>

<style scoped>
.sheet {
  display: grid;
  gap: 16px;
  padding: 24px;
}
.sheet-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
h2 {
  font-size: var(--t-xl);
}
.types {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(150px, 1fr));
  gap: 10px;
}
.type {
  display: grid;
  gap: 6px;
  align-content: start;
  text-align: left;
  padding: 14px;
  border-radius: var(--radius-m);
  background: var(--surface-2);
  border: 1.5px solid transparent;
  transition: border-color 140ms, transform 140ms var(--ease-spring);
}
.type:hover,
.type:focus-visible {
  border-color: var(--accent);
}
.type:active {
  transform: scale(0.98);
}
.ti {
  display: grid;
  place-items: center;
  width: 38px;
  height: 38px;
  border-radius: 12px;
  background: var(--accent-soft);
  color: var(--accent);
}
.tn {
  font-weight: var(--weight-strong);
}
.tb {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  line-height: 1.35;
}
.form {
  display: grid;
  gap: 14px;
}
.row2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.row3 {
  display: grid;
  grid-template-columns: 1fr 1fr 1fr;
  gap: 10px;
}
.picker {
  list-style: none;
  max-height: 220px;
  overflow: auto;
  border-radius: var(--radius-s);
  border: 1px solid var(--line);
  padding: 4px;
}
.picker button {
  display: grid;
  grid-template-columns: 1fr auto auto;
  gap: 10px;
  align-items: center;
  width: 100%;
  text-align: left;
  padding: 8px 10px;
  border-radius: 8px;
}
.picker button:hover {
  background: var(--surface-2);
}
.picker button.picked {
  background: var(--accent-soft);
}
.art {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(112px, 1fr));
  gap: 8px;
}
.art-pick {
  display: grid;
  gap: 6px;
  padding: 6px;
  border-radius: var(--radius-s);
  border: 1px solid var(--line);
  text-align: left;
}
.art-pick:hover {
  background: var(--surface-2);
}
.art-pick.picked {
  background: var(--accent-soft);
  border-color: var(--accent);
}
.art-thumb {
  display: grid;
  place-items: center;
  aspect-ratio: 16 / 10;
  overflow: hidden;
  border-radius: calc(var(--radius-s) - 2px);
  background: var(--surface-2);
  color: var(--ink-muted);
}
.art-thumb img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
.art-name {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.pn {
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
}
.pid {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.none {
  padding: 10px;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.area {
  min-height: 84px;
  padding: 10px 14px;
  resize: vertical;
  font-family: inherit;
}
.hint {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  line-height: 1.5;
}
.hint code {
  color: var(--ink);
}
.preview {
  font-family: var(--font-display);
  font-size: var(--t-l);
}
.err {
  color: var(--danger);
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
}
.ok {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.action {
  display: grid;
  gap: 8px;
  padding: 12px;
  border-radius: var(--radius-s);
  background: var(--surface-2);
}
.targets {
  min-height: 84px;
  padding: 6px;
}
.check {
  display: flex;
  gap: 8px;
  align-items: center;
  font-size: var(--t-s);
}
.look summary {
  cursor: pointer;
  font-weight: var(--weight-strong);
}
.look {
  display: grid;
  gap: 10px;
}
.cpair {
  display: flex;
  align-items: center;
  gap: 8px;
}
.cpair input[type='color'] {
  width: 48px;
  height: 36px;
  border: 1px solid var(--line);
  border-radius: 8px;
  background: none;
}
.foot {
  display: flex;
  gap: 8px;
  align-items: center;
}
.grow {
  flex: 1;
}
</style>
