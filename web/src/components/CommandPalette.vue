<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import Icon from './Icon.vue'
import { useHass } from '@/stores/hass'
import { useAutomations } from '@/stores/automations'
import { useScripts } from '@/stores/scripts'
import { usePlugins } from '@/stores/plugins'
import { useServerSettings } from '@/stores/settings'
import { useDashboards } from '@/dashboards/store'
import { useSettingsPages } from '@/settings/pages'
import { deviceName, HELPER_DOMAINS } from '@/ha/registry'
import { useThemeStore } from '@/stores/theme'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { domainOf, entityName, iconFor, TOGGLEABLE } from '@/utils/entity'
import { GROUP_LABEL, placeCommands, rank, searchable, type Command } from '@/utils/palette'
import { markSeen } from '@/news'
import { playAnswer, speakAnswers } from '@/voice/speak'
import { canListen, openMic } from '@/voice/listen'
import NewPip from './NewPip.vue'
import { t } from '@/i18n'

const hass = useHass()
const theme = useThemeStore()
const ui = useUi()
const toasts = useToasts()
const router = useRouter()
const query = ref('')
const activeIdx = ref(0)
const input = ref<HTMLInputElement | null>(null)
const list = ref<HTMLElement | null>(null)

const close = () => (ui.paletteOpen = false)
const svc = (d: string, s: string, id: string) => () => hass.callService(d, s, undefined, { entity_id: id }).catch(() => {})

const automations = useAutomations()
const scripts = useScripts()
const plugins = usePlugins()
const dashboards = useDashboards()
const serverSettings = useServerSettings()
const { pages: settingsPages } = useSettingsPages()
const helperKinds = new Set<string>(HELPER_DOMAINS)

/** Pages, the lights-off action, themes and the account: few, and they rarely change. */
const fixedCommands = computed<Command[]>(() => {
  const go = (id: string, page: string, to: string, icon: Command['icon']): Command => ({ id: `go-${id}`, title: t('pal.go', { page }), icon, group: 'go', run: () => router.push(to), weight: 5 })
  const out: Command[] = [
    go('home', t('nav.home'), '/', 'home'),
    go('entities', t('nav.entities'), '/entities', 'list'),
    { ...go('history', t('nav.history'), '/history', 'chart'), keywords: 'graph chart statistics past' },
    { ...go('logbook', t('nav.logbook'), '/logbook', 'clock'), keywords: 'log events changes activity feed who' },
    go('automations', t('nav.automations'), '/automations', 'bolt'),
    go('scripts', t('nav.scripts'), '/scripts', 'code'),
    go('scenes', t('nav.scenes'), '/scenes', 'sparkle'),
    go('energy', t('nav.energy'), '/energy', 'leaf'),
    go('plugins', t('nav.plugins'), '/plugins', 'package'),
    go('settings', t('nav.settings'), '/settings', 'sliders'),
  ]
  for (const th of theme.themes) out.push({ id: `theme-${th.id}`, title: t('pal.use_theme', { name: th.name }), icon: 'palette', group: 'themes', run: () => theme.choose(th.id), weight: 2 })
  out.push({ id: 'theme-system', title: t('pal.match_system'), icon: 'palette', group: 'themes', run: () => theme.setMode('system'), weight: 2 })
  out.push({ id: 'theme-light', title: t('pal.light_mode'), icon: 'sun', group: 'themes', run: () => theme.setMode('light'), weight: 2 })
  out.push({ id: 'theme-dark', title: t('pal.dark_mode'), icon: 'moon', group: 'themes', run: () => theme.setMode('dark'), weight: 2 })
  out.push({ id: 'nav-tokens', title: t('pal.new_token'), icon: 'key', group: 'go', run: () => router.push('/settings/tokens?new=1'), weight: 2 })
  out.push({ id: 'nav-dev', title: t('pal.api_ref'), icon: 'code', group: 'go', run: () => router.push('/settings/developer'), weight: 2 })
  out.push({ id: 'logout', title: t('op.sign_out'), icon: 'logout', group: 'account', run: () => hass.logout(), weight: 0 })
  return out
})

/** Every entity: a control where it has one, and its details. Rebuilt as states change. */
const entityCommands = computed<Command[]>(() => {
  const out: Command[] = []
  const lit = hass.entityList.filter((e) => domainOf(e.entity_id) === 'light' && e.state === 'on')
  if (lit.length) out.push({ id: 'all-off', title: t('pal.all_off'), hint: t('pal.n_on', { count: lit.length }), icon: 'bulb', group: 'actions', run: () => hass.callService('light', 'turn_off', undefined, { entity_id: lit.map((l) => l.entity_id) }).catch(() => {}), weight: 20 })
  const platform = new Map(hass.registry.map((r) => [r.entity_id, r.platform]))
  for (const e of hass.entityList) {
    const d = domainOf(e.entity_id)
    const area = hass.areaName(e.entity_id)
    const name = entityName(e, area)
    const hint = area
    const keywords = `${e.entity_id} ${d.replace(/_/g, ' ')}`
    if (d === 'scene') out.push({ id: `scene-${e.entity_id}`, title: t('sc.activate_named', { name }), icon: 'sparkle', group: 'scenes', run: () => hass.callService('scene', 'turn_on', undefined, { entity_id: e.entity_id }).then(() => toasts.push(t('pal.scene_on', { name }), 'success')).catch(() => {}), weight: 15 })
    else if (TOGGLEABLE.has(d)) out.push({ id: `t-${e.entity_id}`, title: t(e.state === 'on' ? 'pal.turn_off' : 'pal.turn_on', { name }), hint, icon: iconFor(e), group: 'controls', keywords, run: svc(d, e.state === 'on' ? 'turn_off' : 'turn_on', e.entity_id), weight: 10 })
    else if (d === 'cover') out.push({ id: `c-${e.entity_id}`, title: t(e.state === 'closed' ? 'pal.open' : 'pal.close', { name }), hint, icon: iconFor(e), group: 'controls', keywords, run: svc('cover', e.state === 'closed' ? 'open_cover' : 'close_cover', e.entity_id), weight: 10 })
    else if (d === 'lock' && e.state === 'unlocked') out.push({ id: `l-${e.entity_id}`, title: t('pal.lock', { name }), hint, icon: 'lock', group: 'controls', keywords, run: svc('lock', 'lock', e.entity_id), weight: 10 })
    else if (d === 'media_player') out.push({ id: `m-${e.entity_id}`, title: t(e.state === 'playing' ? 'pal.pause' : 'pal.play', { name }), hint, icon: 'speaker', group: 'controls', keywords, run: svc('media_player', 'media_play_pause', e.entity_id), weight: 10 })
    const helper = helperKinds.has(d) || helperKinds.has(platform.get(e.entity_id) ?? '')
    if (helper) out.push({ id: `show-${e.entity_id}`, title: name, hint: hint ?? e.entity_id, icon: iconFor(e), group: 'helpers', keywords: `${keywords} ${t('settings.page.helpers')}`, run: () => ui.openEntity(e.entity_id), weight: 3 })
    else out.push({ id: `show-${e.entity_id}`, title: t('pal.show', { name }), hint: hint ?? e.entity_id, icon: iconFor(e), group: 'details', keywords, run: () => ui.openEntity(e.entity_id), weight: 0 })
  }
  return out
})

/** Dashboards, areas, devices, automations, scripts, plugins and settings, from the stores. */
const placeList = computed<Command[]>(() => {
  const areaName = new Map(hass.areas.map((a) => [a.area_id, a.name]))
  const pageLabel = new Map(settingsPages.value.map((p) => [p.id, p.label]))
  return placeCommands(
    {
      dashboards: dashboards.list.map((d) => ({ id: d.dashboard_id, title: d.title })),
      areas: hass.areas.map((a) => ({ id: a.area_id, name: a.name, aliases: a.aliases })),
      devices: hass.devices.map((d) => ({ id: d.id, name: deviceName(d), area: d.area_id ? areaName.get(d.area_id) : undefined, maker: d.manufacturer, model: d.model })),
      automations: automations.list.map((a) => ({ id: a.id, alias: a.alias, description: a.description })),
      scripts: scripts.list.map((s) => ({ id: s.id, name: s.config.alias || s.id, description: s.config.description })),
      plugins: plugins.installed.map((p) => ({ id: p.id, name: p.name, summary: p.summary, publisher: p.publisher })),
      settingsPages: settingsPages.value,
      settings: (serverSettings.view?.settings ?? []).map((s) => ({ key: s.key, page: s.page, label: s.label, help: s.help, section: s.section, pageLabel: pageLabel.get(s.page) ?? '' })),
    },
    (to) => void router.push(to),
  )
})

// Folded once per change of each part, not on every keystroke.
const fixedFound = computed(() => fixedCommands.value.map(searchable))
const entityFound = computed(() => entityCommands.value.map(searchable))
const placeFound = computed(() => placeList.value.map(searchable))

/** What the stores haven't fetched yet, asked for once when the palette opens (never per keystroke). */
let loadedFor: unknown = null
function loadSources() {
  if (!hass.ready || hass.mode === 'share' || !hass.conn || loadedFor === hass.conn) return
  loadedFor = hass.conn
  if (dashboards.supported === null) void dashboards.refreshList()
  if (automations.supported === null && !automations.loading) void automations.refresh()
  if (scripts.supported === null && !scripts.loading) void scripts.refresh()
  if (plugins.supported === null && !plugins.loading) void plugins.loadInstalled()
  if (serverSettings.supported === null) void serverSettings.refresh()
}

/** The sentence as typed, said to the home (docs/voice.md): first once it reads like one. When
 *  it asks first ("Unlock Front door?"), the answer's toast has a Yes that says yes. */
async function say(text: string, conversationId?: string) {
  markSeen('voice-agent')
  markSeen('voice-confirm')
  // The answer can take a few seconds: say it's on its way at once.
  const waiting = toasts.push(t('pal.thinking'), 'info', undefined, 30_000)
  let r: Awaited<ReturnType<typeof hass.converse>>
  try {
    r = await hass.converse(text, conversationId)
  } finally {
    toasts.dismiss(waiting)
  }
  if (speakAnswers.value) void hass.speak(r.speech).then((url) => url && playAnswer(url))
  tell(r.speech, r)
}

function tell(text: string, r: { ok: boolean; conversationId?: string }) {
  const asked = r.conversationId
  if (asked) toasts.push(text, 'info', { label: t('pal.yes'), run: () => void say('yes', asked) }, 30_000)
  else toasts.push(text, r.ok ? 'success' : 'error')
}

/** Push-to-talk (docs/voice.md, step 7): shown when the preferred pipeline can hear, on a page
 *  the browser lets use the microphone. */
/** Where an announcement plays: every speaker that's on the network, but not TVs, as voice does. */
const speakers = computed(() =>
  hass.entityList
    .filter((e) => domainOf(e.entity_id) === 'media_player' && e.state !== 'unavailable' && e.state !== 'unknown' && e.attributes.device_class !== 'tv')
    .map((e) => e.entity_id),
)

/** Say it on the speakers, in the voice assistant's own voice (`tts.speak` with no engine named). */
async function announce(text: string, players: string[]) {
  markSeen('announce')
  try {
    await hass.callService('tts', 'speak', { message: text, media_player_entity_id: players })
    toasts.push(t('pal.announced', { count: players.length }), 'success')
  } catch (e) {
    const why = e instanceof Error ? e.message : (e as { message?: string })?.message
    toasts.push(why ? `${t('pal.announce_failed')}: ${why}` : t('pal.announce_failed'), 'error')
  }
}

const canTalk = ref(false)
const talking = ref<'off' | 'opening' | 'listening' | 'thinking'>('off')
let stopTalking: (() => void) | null = null

async function checkTalk() {
  if (hass.mode !== 'live' || !canListen() || !hass.conn) return void (canTalk.value = false)
  try {
    const r = await hass.conn.sendMessagePromise<{ pipelines: { id: string; stt_engine?: string | null }[]; preferred_pipeline: string | null }>({ type: 'assist_pipeline/pipeline/list' })
    canTalk.value = !!r.pipelines.find((p) => p.id === r.preferred_pipeline)?.stt_engine
  } catch {
    canTalk.value = false
  }
}

function micTrouble(e: unknown): string {
  const name = e instanceof DOMException ? e.name : ''
  if (name === 'NotAllowedError' || name === 'SecurityError') return t('pal.mic_blocked')
  if (name === 'NotFoundError') return t('pal.mic_none')
  if (name === 'NotReadableError') return t('pal.mic_busy')
  return e instanceof Error && e.message ? e.message : t('pal.mic_failed')
}

async function talk() {
  if (talking.value === 'listening') return stopTalking?.()
  if (talking.value !== 'off') return
  markSeen('voice-push-to-talk')
  query.value = ''
  talking.value = 'opening'
  try {
    const call = await hass.talk(openMic, {
      speak: speakAnswers.value,
      heard: (text) => (query.value = text),
      listening: (on) => (talking.value = on ? 'listening' : 'thinking'),
    })
    stopTalking = call.stop
    const a = await call.answer
    if (a.audio) playAnswer(a.audio)
    close()
    tell(a.heard ? `“${a.heard}” · ${a.speech}` : a.speech, a)
  } catch (e) {
    toasts.push(micTrouble(e), 'error')
  } finally {
    stopTalking = null
    talking.value = 'off'
  }
}

const placeholder = computed(() =>
  talking.value === 'listening' ? t('pal.listening') : talking.value === 'thinking' ? t('pal.thinking') : talking.value === 'opening' ? t('pal.opening_mic') : t('pal.placeholder'),
)

const results = computed<Command[]>(() => {
  if (!ui.paletteOpen) return []
  const q = query.value
  if (!q.trim()) return [...fixedCommands.value, ...entityCommands.value].filter((c) => c.weight && c.weight >= 5 && ['go', 'actions', 'scenes'].includes(c.group)).slice(0, 12)
  const found = rank(q, [...fixedFound.value, ...placeFound.value, ...entityFound.value])
  const words = q.trim().split(/\s+/).length
  if (words < 2 || hass.mode === 'share') return found
  const text = q.trim()
  const sayIt: Command = { id: 'say', title: t('pal.say', { text }), hint: t('pal.to_home'), icon: 'speaker', group: 'voice', run: () => say(text) }
  const out = words >= 3 ? [sayIt, ...found] : [...found, sayIt]
  const players = speakers.value
  if (players.length) out.push({ id: 'announce', title: t('pal.announce', { text }), hint: t('pal.on_speakers', { count: players.length }), icon: 'mdi:bullhorn', group: 'voice', run: () => announce(text, players) })
  return out
})

watch(query, () => (activeIdx.value = 0))
watch(() => results.value.length, (n) => { if (activeIdx.value >= n) activeIdx.value = 0 })
watch(
  () => ui.paletteOpen,
  async (o) => {
    if (o) {
      query.value = ''
      activeIdx.value = 0
      loadSources()
      void checkTalk()
      await nextTick()
      input.value?.focus()
    } else stopTalking?.()
  },
)

/** The groups quick actions gained when it learned to find everything. */
const PLACES = new Set(['dashboards', 'areas', 'devices', 'automations', 'scripts', 'helpers', 'plugins', 'settings'])

function run(c: Command) {
  close()
  if (PLACES.has(c.group)) markSeen('search-everything')
  c.run()
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') {
    e.preventDefault()
    activeIdx.value = (activeIdx.value + 1) % Math.max(1, results.value.length)
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    activeIdx.value = (activeIdx.value - 1 + results.value.length) % Math.max(1, results.value.length)
  } else if (e.key === 'Enter') {
    const c = results.value[activeIdx.value]
    if (c) run(c)
  } else if (e.key === 'Escape') {
    close()
  } else return
  nextTick(() => list.value?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' }))
}
</script>

<template>
  <Teleport to="body">
    <Transition name="pal">
      <div v-if="ui.paletteOpen" class="root" @keydown="onKey">
        <div class="scrim" @click="close"></div>
        <div class="box" role="dialog" aria-modal="true" :aria-label="t('pal.dialog')">
          <div class="search">
            <Icon name="search" :size="20" />
            <input
              ref="input"
              v-model="query"
              class="q"
              type="text"
              :placeholder="placeholder"
              :readonly="talking !== 'off'"
              role="combobox"
              aria-expanded="true"
              aria-controls="pal-list"
              :aria-activedescendant="results[activeIdx] ? `pal-${results[activeIdx]!.id}` : undefined"
              aria-autocomplete="list"
              autocomplete="off"
              spellcheck="false"
            />
            <button
              v-if="canTalk"
              type="button"
              class="mic"
              :class="talking"
              data-testid="push-to-talk"
              :aria-label="talking === 'listening' ? t('pal.done_speaking') : t('pal.say_command')"
              :aria-pressed="talking !== 'off'"
              :disabled="talking === 'opening' || talking === 'thinking'"
              @click="talk"
            >
              <Icon name="mic" :size="20" />
            </button>
            <NewPip v-if="canTalk" id="voice-push-to-talk" />
            <NewPip id="search-everything" />
            <NewPip v-if="speakers.length" id="announce" />
            <kbd>Esc</kbd>
          </div>
          <ul id="pal-list" ref="list" class="list" role="listbox" :aria-label="t('pal.g_actions')">
            <li
              v-for="(c, i) in results"
              :id="`pal-${c.id}`"
              :key="c.id"
              role="option"
              :aria-selected="i === activeIdx"
              class="item"
              @click="run(c)"
              @mousemove="activeIdx = i"
            >
              <span class="ic"><Icon :name="c.icon" :size="18" /></span>
              <span class="title">{{ c.title }}</span>
              <span v-if="c.hint" class="hint">{{ c.hint }}</span>
              <span class="group">{{ t(GROUP_LABEL[c.group]) }}</span>
            </li>
            <li v-if="!results.length" class="none" role="presentation">{{ t('pal.none', { q: query }) }}</li>
          </ul>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.root {
  position: fixed;
  inset: 0;
  z-index: 150;
  display: grid;
  justify-items: center;
  align-items: start;
  padding-top: min(16vh, 140px);
}
.scrim {
  position: absolute;
  inset: 0;
  background: color-mix(in oklab, var(--bg) 50%, rgba(0, 0, 0, 0.5));
  backdrop-filter: blur(4px);
}
.box {
  position: relative;
  width: min(640px, calc(100vw - 24px));
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
  box-shadow: 0 40px 100px -30px rgba(0, 0, 0, 0.65);
  overflow: hidden;
}
.search {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 0 18px;
  border-bottom: 1px solid var(--line);
  color: var(--ink-muted);
}
.q {
  flex: 1;
  min-height: 62px;
  background: transparent;
  border: 0;
  outline: none;
  font-size: var(--t-l);
  color: var(--ink);
}
.q::placeholder {
  color: var(--ink-faint);
}
.mic {
  display: grid;
  place-items: center;
  width: 38px;
  height: 38px;
  border-radius: var(--radius-dot);
  border: 1px solid var(--line);
  background: transparent;
  color: var(--ink-muted);
  cursor: pointer;
}
.mic:hover:not(:disabled) {
  color: var(--ink);
}
.mic.listening {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--accent-ink);
  animation: mic-pulse 1.4s ease-in-out infinite;
}
.mic.thinking,
.mic.opening {
  color: var(--accent);
  cursor: progress;
}
@keyframes mic-pulse {
  50% {
    box-shadow: 0 0 0 6px var(--accent-soft);
  }
}
@media (prefers-reduced-motion: reduce) {
  .mic.listening {
    animation: none;
  }
}
kbd {
  font: inherit;
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  border: 1px solid var(--line);
  border-radius: 6px;
  padding: 2px 7px;
}
@media (hover: none) {
  kbd {
    display: none;
  }
}
.list {
  list-style: none;
  margin: 0;
  padding: 8px;
  max-height: min(56vh, 460px);
  overflow: auto;
}
.item {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 12px;
  border-radius: var(--radius-s);
  cursor: pointer;
}
.item[aria-selected='true'] {
  background: var(--selection-soft);
}
.item[aria-selected='true'] .ic {
  color: var(--selection);
}
.ic {
  color: var(--ink-muted);
}
.title {
  font-weight: var(--weight-strong);
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.group {
  margin-left: auto;
  font-size: var(--t-xs);
  color: var(--ink-faint);
}
.none {
  padding: 18px 12px;
  color: var(--ink-muted);
}
.pal-enter-active,
.pal-leave-active {
  transition: opacity 180ms;
}
.pal-enter-active .box {
  transition: transform 260ms var(--ease-spring), opacity 180ms;
}
.pal-enter-from,
.pal-leave-to {
  opacity: 0;
}
.pal-enter-from .box {
  transform: scale(0.96) translateY(-8px);
}
</style>
