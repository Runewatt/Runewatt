<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import Icon from './Icon.vue'
import type { IconName } from './icons'
import { useHass } from '@/stores/hass'
import { useThemeStore } from '@/stores/theme'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { domainOf, entityName, iconFor, TOGGLEABLE } from '@/utils/entity'
import { fuzzyScore } from '@/utils/fuzzy'
import { markSeen } from '@/news'
import { playAnswer, speakAnswers } from '@/voice/speak'
import { canListen, openMic } from '@/voice/listen'
import NewPip from './NewPip.vue'

interface Command {
  id: string
  title: string
  hint?: string
  icon: IconName
  group: string
  run: () => void
  weight?: number
  keywords?: string
}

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

const commands = computed<Command[]>(() => {
  const out: Command[] = [
    { id: 'go-home', title: 'Go to Home', icon: 'home', group: 'Go to', run: () => router.push('/'), weight: 5 },
    { id: 'go-entities', title: 'Go to Entities', icon: 'list', group: 'Go to', run: () => router.push('/entities'), weight: 5 },
    { id: 'go-plugins', title: 'Go to Plugins', icon: 'package', group: 'Go to', run: () => router.push('/plugins'), weight: 5 },
    { id: 'go-settings', title: 'Go to Settings', icon: 'sliders', group: 'Go to', run: () => router.push('/settings'), weight: 5 },
  ]
  const lit = hass.entityList.filter((e) => domainOf(e.entity_id) === 'light' && e.state === 'on')
  if (lit.length) out.push({ id: 'all-off', title: 'Turn off all lights', hint: `${lit.length} on`, icon: 'bulb', group: 'Actions', run: () => hass.callService('light', 'turn_off', undefined, { entity_id: lit.map((l) => l.entity_id) }).catch(() => {}), weight: 20 })

  for (const e of hass.entityList) {
    const d = domainOf(e.entity_id)
    const area = hass.areaName(e.entity_id)
    const name = entityName(e, area)
    const hint = area
    const keywords = `${e.entity_id} ${d.replace(/_/g, ' ')}`
    if (d === 'scene') out.push({ id: `scene-${e.entity_id}`, title: `Activate ${name}`, icon: 'sparkle', group: 'Scenes', run: () => hass.callService('scene', 'turn_on', undefined, { entity_id: e.entity_id }).then(() => toasts.push(`${name} is on`, 'success')).catch(() => {}), weight: 15 })
    else if (TOGGLEABLE.has(d)) out.push({ id: `t-${e.entity_id}`, title: `Turn ${e.state === 'on' ? 'off' : 'on'} ${name}`, hint, icon: iconFor(e), group: 'Devices', keywords, run: svc(d, e.state === 'on' ? 'turn_off' : 'turn_on', e.entity_id), weight: 10 })
    else if (d === 'cover') out.push({ id: `c-${e.entity_id}`, title: `${e.state === 'closed' ? 'Open' : 'Close'} ${name}`, hint, icon: iconFor(e), group: 'Devices', keywords, run: svc('cover', e.state === 'closed' ? 'open_cover' : 'close_cover', e.entity_id), weight: 10 })
    else if (d === 'lock' && e.state === 'unlocked') out.push({ id: `l-${e.entity_id}`, title: `Lock ${name}`, hint, icon: 'lock', group: 'Devices', keywords, run: svc('lock', 'lock', e.entity_id), weight: 10 })
    else if (d === 'media_player') out.push({ id: `m-${e.entity_id}`, title: `${e.state === 'playing' ? 'Pause' : 'Play'} ${name}`, hint, icon: 'speaker', group: 'Devices', keywords, run: svc('media_player', 'media_play_pause', e.entity_id), weight: 10 })
    out.push({ id: `show-${e.entity_id}`, title: `Show ${name}`, hint: hint ?? e.entity_id, icon: iconFor(e), group: 'Details', keywords, run: () => ui.openEntity(e.entity_id), weight: 0 })
  }
  for (const t of theme.themes) out.push({ id: `theme-${t.id}`, title: `Use the ${t.name} theme`, icon: 'palette', group: 'Themes', run: () => theme.choose(t.id), weight: 2 })
  out.push({ id: 'theme-system', title: 'Match system light and dark', icon: 'palette', group: 'Themes', run: () => theme.setMode('system'), weight: 2 })
  out.push({ id: 'theme-light', title: 'Switch to light mode', icon: 'sun', group: 'Themes', run: () => theme.setMode('light'), weight: 2 })
  out.push({ id: 'theme-dark', title: 'Switch to dark mode', icon: 'moon', group: 'Themes', run: () => theme.setMode('dark'), weight: 2 })
  out.push({ id: 'nav-tokens', title: 'Create an access token', icon: 'key', group: 'Go to', run: () => router.push('/settings/tokens?new=1'), weight: 2 })
  out.push({ id: 'nav-dev', title: 'Open the API and MCP reference', icon: 'code', group: 'Go to', run: () => router.push('/settings/developer'), weight: 2 })
  out.push({ id: 'logout', title: 'Sign out', icon: 'logout', group: 'Account', run: () => hass.logout(), weight: 0 })
  return out
})

/** The sentence as typed, said to the home (docs/voice.md): first once it reads like one. When
 *  it asks first ("Unlock Front door?"), the answer's toast has a Yes that says yes. */
async function say(text: string, conversationId?: string) {
  markSeen('voice-agent')
  markSeen('voice-confirm')
  const r = await hass.converse(text, conversationId)
  if (speakAnswers.value) void hass.speak(r.speech).then((url) => url && playAnswer(url))
  tell(r.speech, r)
}

function tell(text: string, r: { ok: boolean; conversationId?: string }) {
  const asked = r.conversationId
  if (asked) toasts.push(text, 'info', { label: 'Yes', run: () => void say('yes', asked) }, 30_000)
  else toasts.push(text, r.ok ? 'success' : 'error')
}

/** Push-to-talk (docs/voice.md, step 7): shown when the preferred pipeline can hear, on a page
 *  the browser lets use the microphone. */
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
  if (name === 'NotAllowedError' || name === 'SecurityError') return 'The microphone is blocked for this page. Allow it in the browser’s site settings.'
  if (name === 'NotFoundError') return 'No microphone was found.'
  if (name === 'NotReadableError') return 'The microphone is in use by something else.'
  return e instanceof Error && e.message ? e.message : 'The microphone couldn’t open.'
}

async function talk() {
  if (talking.value === 'listening') return stopTalking?.()
  if (talking.value !== 'off') return
  markSeen('voice-push-to-talk')
  query.value = ''
  talking.value = 'opening'
  try {
    const t = await hass.talk(openMic, {
      speak: speakAnswers.value,
      heard: (text) => (query.value = text),
      listening: (on) => (talking.value = on ? 'listening' : 'thinking'),
    })
    stopTalking = t.stop
    const a = await t.answer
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
  talking.value === 'listening' ? 'Listening… say a command' : talking.value === 'thinking' ? 'Thinking…' : talking.value === 'opening' ? 'Opening the microphone…' : 'Turn off the porch light, open settings, switch theme…',
)

const results = computed(() => {
  const q = query.value
  if (!q.trim()) return commands.value.filter((c) => c.weight && c.weight >= 5 && c.group !== 'Devices').slice(0, 12)
  const found = commands.value
    .map((c) => ({ c, s: fuzzyScore(q, `${c.title} ${c.hint ?? ''} ${c.keywords ?? ''}`) }))
    .filter((r) => r.s >= 0)
    .sort((a, b) => b.s + (b.c.weight ?? 0) - (a.s + (a.c.weight ?? 0)))
    .slice(0, 30)
    .map((r) => r.c)
  const words = q.trim().split(/\s+/).length
  if (words < 2 || hass.mode === 'share') return found
  const text = q.trim()
  const sayIt: Command = { id: 'say', title: `Say “${text}”`, hint: 'to the home', icon: 'speaker', group: 'Voice', run: () => say(text) }
  return words >= 3 ? [sayIt, ...found] : [...found, sayIt]
})

watch(results, () => (activeIdx.value = 0))
watch(
  () => ui.paletteOpen,
  async (o) => {
    if (o) {
      query.value = ''
      activeIdx.value = 0
      void checkTalk()
      await nextTick()
      input.value?.focus()
    } else stopTalking?.()
  },
)

function run(c: Command) {
  close()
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
        <div class="box" role="dialog" aria-modal="true" aria-label="Quick actions">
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
              :aria-label="talking === 'listening' ? 'Done speaking' : 'Say a command'"
              :aria-pressed="talking !== 'off'"
              :disabled="talking === 'opening' || talking === 'thinking'"
              @click="talk"
            >
              <Icon name="mic" :size="20" />
            </button>
            <NewPip v-if="canTalk" id="voice-push-to-talk" />
            <kbd>Esc</kbd>
          </div>
          <ul id="pal-list" ref="list" class="list" role="listbox" aria-label="Actions">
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
              <span class="group">{{ c.group }}</span>
            </li>
            <li v-if="!results.length" class="none" role="presentation">Nothing matches “{{ query }}”. Try a room or device name.</li>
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
  border-radius: 50%;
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
  font-weight: 700;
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
  background: var(--accent-soft);
}
.item[aria-selected='true'] .ic {
  color: var(--accent);
}
.ic {
  color: var(--ink-muted);
}
.title {
  font-weight: 700;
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
