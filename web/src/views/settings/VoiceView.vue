<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import VoiceExposure from '@/components/VoiceExposure.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { useUi } from '@/stores/ui'
import { markSeen } from '@/news'
import { speakAnswers } from '@/voice/speak'
import { listens, offers, pipelineLine, portOf, satelliteState, speaks, USUAL_PORTS, voicesFor, type FoundService, type Pipeline, type Tried, type VoiceService } from '@/voice/services'

// Settings › Voice (docs/voice.md, step 4): the Wyoming speech services Runewatt uses, added by
// address or found on the network, what each offers, and a try that says a sentence with one and
// hears it back with another. Satellites (step 6) are added the same way; each row shows what one
// is doing, its Mute switch and which pipeline answers it.

const hass = useHass()
const toasts = useToasts()
const ui = useUi()
const live = computed(() => hass.mode === 'live' && !!hass.conn)

const services = ref<VoiceService[]>([])
const loaded = ref(false)
const loadError = ref('')
const host = ref('')
const port = ref('10300')
const adding = ref(false)
const busy = ref<string | null>(null)
const found = ref<FoundService[] | null>(null)
const looking = ref(false)

async function send<T>(msg: Record<string, unknown> & { type: string }): Promise<T> {
  return hass.conn!.sendMessagePromise<T>(msg)
}
const why = (e: unknown) => (e instanceof Error ? e.message : String(e))

async function load() {
  if (!live.value) return
  try {
    services.value = await send<VoiceService[]>({ type: 'runewatt/voice/services/list' })
    loadError.value = ''
  } catch (e) {
    loadError.value = why(e)
  } finally {
    loaded.value = true
  }
}
onMounted(() => {
  void load()
  void loadPipelines()
})

async function add(h = host.value.trim(), p: number | null = portOf(port.value)) {
  if (!h || !p || adding.value) return
  adding.value = true
  try {
    const s = await send<VoiceService>({ type: 'runewatt/voice/services/add', host: h, port: p })
    services.value = [...services.value, s]
    toasts.push(`Added ${s.name}`, 'success')
    markSeen('voice-services')
    host.value = ''
    if (found.value) found.value = found.value.map((f) => (f.host === h && f.port === p ? { ...f, added: true } : f))
  } catch (e) {
    toasts.push(why(e), 'error')
  } finally {
    adding.value = false
  }
}

async function check(s: VoiceService) {
  busy.value = s.id
  try {
    const next = await send<VoiceService>({ type: 'runewatt/voice/services/check', service_id: s.id })
    services.value = services.value.map((x) => (x.id === s.id ? next : x))
    toasts.push(next.problem ? `${next.name}: ${next.problem}` : `${next.name} answered`, next.problem ? 'error' : 'success')
  } catch (e) {
    toasts.push(why(e), 'error')
  } finally {
    busy.value = null
  }
}

const stateOf = (id: string | undefined) => (id ? hass.entities[id] : undefined)
const muted = (s: VoiceService) => stateOf(s.entities?.mute)?.state === 'on'
const assistants = (s: VoiceService) => (stateOf(s.entities?.pipeline)?.attributes.options as string[] | undefined) ?? ['preferred']

async function mute(s: VoiceService, on: boolean) {
  if (!s.entities?.mute) return
  markSeen('voice-satellites')
  try {
    await hass.callService('switch', on ? 'turn_on' : 'turn_off', {}, { entity_id: s.entities.mute })
  } catch (e) {
    toasts.push(why(e), 'error')
  }
}

async function choose(s: VoiceService, ev: Event) {
  if (!s.entities?.pipeline) return
  markSeen('voice-satellites')
  try {
    await hass.callService('select', 'select_option', { option: (ev.target as HTMLSelectElement).value }, { entity_id: s.entities.pipeline })
  } catch (e) {
    toasts.push(why(e), 'error')
  }
}

async function remove(s: VoiceService) {
  if (!confirm(`Remove ${s.name}? Runewatt stops using it.`)) return
  try {
    await send({ type: 'runewatt/voice/services/remove', service_id: s.id })
    services.value = services.value.filter((x) => x.id !== s.id)
  } catch (e) {
    toasts.push(why(e), 'error')
  }
}

async function look() {
  looking.value = true
  try {
    found.value = await send<FoundService[]>({ type: 'runewatt/voice/services/discover' })
  } catch (e) {
    toasts.push(why(e), 'error')
  } finally {
    looking.value = false
  }
}

// ---- trying: say a sentence, hear it back ----
const speakers = computed(() => services.value.filter(speaks))
const listeners = computed(() => services.value.filter(listens))
const sentence = ref('The kitchen lights are on.')
const tts = ref('')
const asr = ref('')
const trying = ref(false)
const tried = ref<Tried | null>(null)
let player: HTMLAudioElement | null = null

async function tryIt() {
  if (!sentence.value.trim() || trying.value) return
  trying.value = true
  tried.value = null
  try {
    const r = await send<Tried>({
      type: 'runewatt/voice/services/try',
      text: sentence.value.trim(),
      ...(tts.value ? { tts: tts.value } : {}),
      ...(asr.value ? { asr: asr.value } : {}),
    })
    tried.value = r
    play()
  } catch (e) {
    toasts.push(why(e), 'error')
  } finally {
    trying.value = false
  }
}
// ---- pipelines: which services a sentence goes through ----
const pipelines = ref<Pipeline[]>([])
const preferred = ref<string | null>(null)
const languages = ref<string[]>([])
const pipelineError = ref('')
const preferredSpeaks = computed(() => !!pipelines.value.find((p) => p.id === preferred.value)?.tts_engine)
const sttChoices = computed(() => services.value.filter((s) => s.entities?.stt).map((s) => ({ id: s.entities!.stt!, name: s.name })))
const ttsChoices = computed(() => services.value.filter((s) => s.entities?.tts).map((s) => ({ id: s.entities!.tts!, name: s.name })))

async function loadPipelines() {
  if (!live.value) return
  try {
    const r = await send<{ pipelines: Pipeline[]; preferred_pipeline: string | null }>({ type: 'assist_pipeline/pipeline/list' })
    pipelines.value = r.pipelines ?? []
    preferred.value = r.preferred_pipeline
    languages.value = (await send<{ languages: string[] }>({ type: 'assist_pipeline/language/list' })).languages ?? []
    pipelineError.value = ''
  } catch (e) {
    pipelineError.value = why(e)
  }
}
async function change(p: Pipeline, field: keyof Pipeline, ev: Event) {
  const raw = (ev.target as HTMLInputElement | HTMLSelectElement).value.trim()
  if (field === 'name' && !raw) return void ((ev.target as HTMLInputElement).value = p.name)
  const value = raw === '' ? null : raw
  if ((p[field] ?? null) === value) return
  try {
    const next = await send<Pipeline>({ type: 'assist_pipeline/pipeline/update', pipeline_id: p.id, [field]: value, ...(field === 'tts_engine' ? { tts_voice: null } : {}) })
    pipelines.value = pipelines.value.map((x) => (x.id === p.id ? next : x))
  } catch (e) {
    toasts.push(why(e), 'error')
    pipelines.value = [...pipelines.value]
  }
}
async function addPipeline() {
  try {
    const p = await send<Pipeline>({ type: 'assist_pipeline/pipeline/create', name: 'New pipeline', language: languages.value[0] ?? 'en' })
    pipelines.value = [...pipelines.value, p]
  } catch (e) {
    toasts.push(why(e), 'error')
  }
}
async function prefer(p: Pipeline) {
  try {
    await send({ type: 'assist_pipeline/pipeline/set_preferred', pipeline_id: p.id })
    preferred.value = p.id
  } catch (e) {
    toasts.push(why(e), 'error')
  }
}
async function removePipeline(p: Pipeline) {
  if (!confirm(`Delete the ${p.name} pipeline?`)) return
  try {
    await send({ type: 'assist_pipeline/pipeline/delete', pipeline_id: p.id })
    pipelines.value = pipelines.value.filter((x) => x.id !== p.id)
  } catch (e) {
    toasts.push(why(e), 'error')
  }
}

function play() {
  if (!tried.value) return
  player?.pause()
  player = new Audio(`data:audio/wav;base64,${tried.value.wav}`)
  void player.play().catch(() => {})
}
</script>

<template>
  <div class="voice">
    <section v-if="!live" class="card" aria-label="Voice">
      <p class="hint" data-testid="voice-demo">Speech services run on your own network and are added to your own Runewatt server, so the demo doesn’t have them.</p>
    </section>

    <template v-else>
      <section class="card" aria-label="Speech services">
        <h2>Speech services</h2>
        <p class="hint">
          Runewatt hears and speaks through Wyoming services: faster-whisper turns speech into text, Piper turns text into speech, openWakeWord listens for a
          wake word. Each runs as its own small server, usually a container. Voice satellites (wyoming-satellite on a Raspberry Pi, and the like) are added
          the same way, usually at port 10700: Runewatt keeps each connected, hears what’s said after its wake word, and answers through its speaker. Timers set on a satellite ring on it, and
          what it’s told to do shows in each device’s history as “by voice, on” the satellite. Wyoming has no encryption or sign-in, so keep them on your own network, or reach
          them over a VPN. Runewatt sends them only audio and text.
        </p>
        <p v-if="loadError" class="err" role="alert">{{ loadError }}</p>
        <p v-else-if="loaded && !services.length" class="hint" data-testid="voice-none">No speech services yet.</p>
        <ul v-else class="list">
          <li v-for="s in services" :key="s.id" :data-service="s.id">
            <div class="what">
              <span class="name">{{ s.name }}</span>
              <span class="addr">{{ s.host }}:{{ s.port }}</span>
              <span v-for="o in offers(s.info)" :key="o.label + o.text" class="offer"><b>{{ o.label }}:</b> {{ o.text }}</span>
              <span v-if="s.problem" class="err"><Icon name="alert" :size="14" /> {{ s.problem }}</span>
              <span v-if="s.entities?.satellite" class="sat-state" data-testid="satellite-state">
                {{ satelliteState(stateOf(s.entities.satellite)?.state, muted(s)) }}<NewPip :ids="['voice-satellites', 'voice-timers']" />
              </span>
            </div>
            <div v-if="s.entities?.satellite" class="sat" :data-satellite="s.id">
              <label class="switch">
                <input type="checkbox" role="switch" :checked="muted(s)" @change="mute(s, ($event.target as HTMLInputElement).checked)" />
                <span class="track" aria-hidden="true"><span class="thumb"></span></span>
                <span>Mute</span>
              </label>
              <label class="field">
                <span>Assistant</span>
                <select class="input" :value="stateOf(s.entities.pipeline)?.state ?? 'preferred'" @change="choose(s, $event)">
                  <option v-for="o in assistants(s)" :key="o" :value="o">{{ o === 'preferred' ? 'The preferred pipeline' : o }}</option>
                </select>
              </label>
              <button type="button" class="btn btn-small" @click="ui.openEntity(s.entities.satellite!)">Room and details</button>
            </div>
            <button type="button" class="btn btn-small" :disabled="busy === s.id" @click="check(s)"><Icon name="restart" :size="16" />Check</button>
            <button type="button" class="icon-btn" :aria-label="`Remove ${s.name}`" @click="remove(s)"><Icon name="trash" :size="18" /></button>
          </li>
        </ul>
      </section>

      <section class="card" aria-label="Add a speech service">
        <h2>Add a speech service</h2>
        <form class="add" @submit.prevent="add()">
          <label class="field grow">
            <span>Host name or IP address</span>
            <input v-model="host" class="input" maxlength="253" placeholder="192.168.1.20" spellcheck="false" autocapitalize="off" data-testid="voice-host" />
          </label>
          <label class="field port">
            <span>Port</span>
            <input v-model="port" class="input" inputmode="numeric" maxlength="5" data-testid="voice-port" />
          </label>
          <button type="submit" class="btn btn-primary" :disabled="!host.trim() || !portOf(port) || adding" data-testid="voice-add"><Icon name="plus" :size="18" />Add</button>
        </form>
        <p class="hint">Usual ports: <template v-for="(u, i) in USUAL_PORTS" :key="u.port">{{ i ? ', ' : '' }}{{ u.port }} {{ u.what }}</template>.</p>
        <div class="look">
          <button type="button" class="btn" :disabled="looking" data-testid="voice-look" @click="look"><Icon name="search" :size="16" />{{ looking ? 'Looking…' : 'Look on the network' }}</button>
          <span v-if="found && !found.length" class="hint">None announce themselves. Add one by its address.</span>
        </div>
        <ul v-if="found?.length" class="list">
          <li v-for="f in found" :key="`${f.host}:${f.port}`">
            <div class="what">
              <span class="name">{{ f.name }}</span>
              <span class="addr">{{ f.host }}:{{ f.port }}</span>
            </div>
            <span v-if="f.added" class="hint">Added</span>
            <button v-else type="button" class="btn btn-small" :disabled="adding" @click="add(f.host, f.port)"><Icon name="plus" :size="16" />Add</button>
          </li>
        </ul>
      </section>

      <section v-if="speakers.length && listeners.length" class="card" aria-label="Try speech">
        <h2>Try it</h2>
        <p class="hint">Runewatt says the sentence with a text-to-speech service, plays it here, and hears it back with a speech-to-text service.</p>
        <form class="add" @submit.prevent="tryIt">
          <label class="field grow">
            <span>Sentence</span>
            <input v-model="sentence" class="input" maxlength="200" data-testid="voice-sentence" />
          </label>
          <label v-if="speakers.length > 1" class="field">
            <span>Said by</span>
            <select v-model="tts" class="input">
              <option value="">{{ speakers[0]!.name }}</option>
              <option v-for="s in speakers.slice(1)" :key="s.id" :value="s.id">{{ s.name }}</option>
            </select>
          </label>
          <label v-if="listeners.length > 1" class="field">
            <span>Heard by</span>
            <select v-model="asr" class="input">
              <option value="">{{ listeners[0]!.name }}</option>
              <option v-for="s in listeners.slice(1)" :key="s.id" :value="s.id">{{ s.name }}</option>
            </select>
          </label>
          <button type="submit" class="btn btn-primary" :disabled="!sentence.trim() || trying" data-testid="voice-try"><Icon name="speaker" :size="18" />{{ trying ? 'Trying…' : 'Try' }}</button>
        </form>
        <div v-if="tried" class="tried" role="status" data-testid="voice-tried">
          <span><b>Heard:</b> “{{ tried.heard || '(nothing)' }}”</span>
          <button type="button" class="btn btn-small" @click="play"><Icon name="play" :size="16" />Play again ({{ tried.seconds.toFixed(1) }} s)</button>
        </div>
      </section>
      <section v-else-if="loaded && services.length" class="card" aria-label="Try speech">
        <p class="hint">Add a text-to-speech and a speech-to-text service to try them together.</p>
      </section>

      <section class="card" aria-label="Pipelines">
        <div class="head">
          <h2>Pipelines</h2>
          <button type="button" class="btn btn-small" data-testid="pipeline-add" @click="addPipeline"><Icon name="plus" :size="16" />Add a pipeline</button>
        </div>
        <p class="hint">
          A pipeline is the way a sentence goes: speech to text, then Runewatt’s own agent, then text to speech. Satellites and push-to-talk use the preferred
          one unless they name another; one per language, say.
        </p>
        <p v-if="pipelineError" class="err" role="alert">{{ pipelineError }}</p>
        <label class="switch">
          <input v-model="speakAnswers" type="checkbox" role="switch" :disabled="!preferredSpeaks && !speakAnswers" data-testid="voice-speak" />
          <span class="track" aria-hidden="true"><span class="thumb"></span></span>
          <span>Speak answers from quick actions on this device<NewPip id="voice-speak" /></span>
        </label>
        <p v-if="!preferredSpeaks" class="hint">To speak answers, give the preferred pipeline a text-to-speech service.</p>
        <ul class="list">
          <li v-for="p in pipelines" :key="p.id" class="pipeline" :data-pipeline="p.id">
            <div class="fields">
              <label class="field">
                <span>Name</span>
                <input class="input" :value="p.name" maxlength="64" @change="change(p, 'name', $event)" />
              </label>
              <label class="field">
                <span>Language</span>
                <select class="input" :value="p.language" @change="change(p, 'language', $event)">
                  <option v-for="l in languages" :key="l" :value="l">{{ l }}</option>
                  <option v-if="!languages.includes(p.language)" :value="p.language">{{ p.language }}</option>
                </select>
              </label>
              <label class="field">
                <span>Speech to text</span>
                <select class="input" :value="p.stt_engine ?? ''" data-testid="pipeline-stt" @change="change(p, 'stt_engine', $event)">
                  <option value="">None: typed only</option>
                  <option v-for="c in sttChoices" :key="c.id" :value="c.id">{{ c.name }}</option>
                </select>
              </label>
              <label class="field">
                <span>Text to speech</span>
                <select class="input" :value="p.tts_engine ?? ''" data-testid="pipeline-tts" @change="change(p, 'tts_engine', $event)">
                  <option value="">None: answers as text</option>
                  <option v-for="c in ttsChoices" :key="c.id" :value="c.id">{{ c.name }}</option>
                </select>
              </label>
              <label v-if="p.tts_engine" class="field">
                <span>Voice</span>
                <select class="input" :value="p.tts_voice ?? ''" @change="change(p, 'tts_voice', $event)">
                  <option value="">The service’s own choice</option>
                  <option v-for="v in voicesFor(services, p.tts_engine)" :key="v" :value="v">{{ v }}</option>
                </select>
              </label>
            </div>
            <div class="row">
              <span class="hint">{{ pipelineLine(p, services) }}</span>
              <span v-if="preferred === p.id" class="badge" data-testid="pipeline-preferred">Preferred</span>
              <button v-else type="button" class="btn btn-small" @click="prefer(p)">Prefer</button>
              <button v-if="preferred !== p.id" type="button" class="icon-btn" :aria-label="`Delete ${p.name}`" @click="removePipeline(p)"><Icon name="trash" :size="18" /></button>
            </div>
          </li>
        </ul>
      </section>

      <VoiceExposure />
    </template>
  </div>
</template>

<style scoped>
.voice {
  display: grid;
  gap: 20px;
}
.card {
  display: grid;
  gap: 12px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  font-size: var(--t-l);
}
.hint {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.err {
  margin: 0;
  color: var(--danger);
  font-size: var(--t-s);
}
.add {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
}
.grow {
  flex: 1;
  min-width: 200px;
}
.port {
  width: 110px;
}
.look {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 10px 0;
  border-top: var(--outline);
}
.what {
  flex: 1;
  min-width: 200px;
  display: grid;
  gap: 2px;
}
.name {
  font-weight: 600;
}
.addr {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
.offer {
  font-size: var(--t-s);
}
.sat-state {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.sat {
  flex-basis: 100%;
  display: flex;
  flex-wrap: wrap;
  align-items: end;
  gap: 12px;
}
.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
.list li.pipeline {
  display: grid;
  gap: 8px;
}
.fields {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
}
.fields .field {
  min-width: 160px;
  flex: 1;
}
.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}
.row .hint {
  flex: 1;
}
.badge {
  padding: 2px 10px;
  border-radius: 999px;
  background: var(--accent-soft);
  font-size: var(--t-s);
}
.switch {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  min-height: 40px;
  cursor: pointer;
  font-size: var(--t-s);
}
.switch input {
  position: absolute;
  opacity: 0;
  width: 1px;
  height: 1px;
}
.track {
  position: relative;
  flex: none;
  width: 46px;
  height: 28px;
  border-radius: 99px;
  background: var(--surface-3);
  transition: background-color 160ms;
}
.thumb {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  background: var(--ink);
  transition: transform 180ms var(--ease-spring);
}
.switch:has(input:disabled) {
  opacity: 0.5;
  cursor: default;
}
.switch input:checked + .track {
  background: var(--accent);
}
.switch input:checked + .track .thumb {
  transform: translateX(18px);
  background: var(--accent-ink);
}
.switch input:focus-visible + .track {
  box-shadow: 0 0 0 3px var(--bg), 0 0 0 5.5px var(--accent);
}
.tried {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
}
</style>
