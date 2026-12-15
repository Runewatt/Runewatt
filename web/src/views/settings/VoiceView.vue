<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import VoiceBrain from '@/components/VoiceBrain.vue'
import VoiceExposure from '@/components/VoiceExposure.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { useUi } from '@/stores/ui'
import { markSeen } from '@/news'
import { num, t as tr } from '@/i18n'
import { speakAnswers } from '@/voice/speak'
import { useBusy, vBusy } from '@/composables/busy'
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
/** The service being added: `form` for the address typed in, or the found one's `host:port`. */
const adding = ref<string | null>(null)
/** Removing, preferring and adding pipelines while the server answers. */
const work = useBusy()
/** Pipeline field changes still waiting for the server, by pipeline: its row shows a spinner. */
const changing = reactive(new Map<string, number>())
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

async function add(h = host.value.trim(), p: number | null = portOf(port.value), key = 'form') {
  if (!h || !p || adding.value) return
  adding.value = key
  try {
    const s = await send<VoiceService>({ type: 'runewatt/voice/services/add', host: h, port: p })
    services.value = [...services.value, s]
    toasts.push(tr('vo.added_x', { name: s.name }), 'success')
    markSeen('voice-services')
    host.value = ''
    if (found.value) found.value = found.value.map((f) => (f.host === h && f.port === p ? { ...f, added: true } : f))
  } catch (e) {
    toasts.push(why(e), 'error')
  } finally {
    adding.value = null
  }
}

async function check(s: VoiceService) {
  if (busy.value) return
  busy.value = s.id
  try {
    const next = await send<VoiceService>({ type: 'runewatt/voice/services/check', service_id: s.id })
    services.value = services.value.map((x) => (x.id === s.id ? next : x))
    toasts.push(next.problem ? `${next.name}: ${next.problem}` : tr('vo.answered', { name: next.name }), next.problem ? 'error' : 'success')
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
  if (!confirm(tr('vo.confirm_remove', { name: s.name }))) return
  try {
    await send({ type: 'runewatt/voice/services/remove', service_id: s.id })
    services.value = services.value.filter((x) => x.id !== s.id)
  } catch (e) {
    toasts.push(why(e), 'error')
  }
}

async function look() {
  if (looking.value) return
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
const sentence = ref(tr('vo.sentence_default'))
const tts = ref('')
const asr = ref('')
const voice = ref('')
const trying = ref(false)
const tried = ref<Tried | null>(null)
// The tried sentence's audio: playing, how far along (0..1), and whether it played to the end.
const playing = ref(false)
const progress = ref(0)
const played = ref(false)
let player: HTMLAudioElement | null = null
let audioUrl = ''
const speaker = computed(() => speakers.value.find((s) => s.id === tts.value) ?? speakers.value[0])
const speakerVoices = computed(() => (speaker.value?.info.tts ?? []).flatMap((p) => (p.voices ?? []).map((v) => v.name)))
watch(tts, () => (voice.value = ''))

async function tryIt() {
  if (!sentence.value.trim() || trying.value) return
  trying.value = true
  stop()
  // The last result stays (dimmed) until the new one arrives, so nothing below it moves.
  try {
    const r = await send<Tried>({
      type: 'runewatt/voice/services/try',
      text: sentence.value.trim(),
      ...(tts.value ? { tts: tts.value } : {}),
      ...(asr.value ? { asr: asr.value } : {}),
      ...(voice.value ? { voice: voice.value } : {}),
    })
    tried.value = r
    if (audioUrl) URL.revokeObjectURL(audioUrl)
    audioUrl = URL.createObjectURL(new Blob([Uint8Array.from(atob(r.wav), (c) => c.charCodeAt(0))], { type: 'audio/wav' }))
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
function voiceLabel(engine: string | null, name: string) {
  const voice = services.value.find((s) => s.entities?.tts === engine)?.voices?.find((v) => v.id === name)
  return voice?.license.includes('NC') ? `${name} (noncommercial)` : name
}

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
  changing.set(p.id, (changing.get(p.id) ?? 0) + 1)
  try {
    const next = await send<Pipeline>({ type: 'assist_pipeline/pipeline/update', pipeline_id: p.id, [field]: value, ...(field === 'tts_engine' ? { tts_voice: null } : {}) })
    pipelines.value = pipelines.value.map((x) => (x.id === p.id ? next : x))
  } catch (e) {
    toasts.push(why(e), 'error')
    pipelines.value = [...pipelines.value]
  } finally {
    const n = (changing.get(p.id) ?? 1) - 1
    if (n) changing.set(p.id, n)
    else changing.delete(p.id)
  }
}
async function addPipeline() {
  try {
    const p = await send<Pipeline>({ type: 'assist_pipeline/pipeline/create', name: tr('vo.new_pipeline'), language: languages.value[0] ?? 'en' })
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
  if (!confirm(tr('vo.confirm_delete', { name: p.name }))) return
  try {
    await send({ type: 'assist_pipeline/pipeline/delete', pipeline_id: p.id })
    pipelines.value = pipelines.value.filter((x) => x.id !== p.id)
  } catch (e) {
    toasts.push(why(e), 'error')
  }
}

const usualPorts = computed(() => tr('vo.usual', { list: USUAL_PORTS.map((u) => `${u.port} ${u.what}`).join(', ') }))

function play() {
  if (!audioUrl) return
  stop()
  const a = new Audio(audioUrl)
  player = a
  played.value = false
  progress.value = 0
  playing.value = true
  a.addEventListener('timeupdate', () => {
    if (player === a && a.duration > 0) progress.value = Math.min(1, a.currentTime / a.duration)
  })
  a.addEventListener('ended', () => {
    if (player !== a) return
    playing.value = false
    played.value = true
    progress.value = 1
  })
  a.play().catch((e: unknown) => {
    if (player !== a) return
    playing.value = false
    // A browser that won't play without a tap says NotAllowedError: the Play button is that tap.
    if ((e as Error)?.name !== 'NotAllowedError') toasts.push(tr('vo.cant_play', { why: (e as Error)?.message || String(e) }), 'error')
  })
}
function stop() {
  player?.pause()
  player = null
  playing.value = false
}
onBeforeUnmount(() => {
  stop()
  if (audioUrl) URL.revokeObjectURL(audioUrl)
})
</script>

<template>
  <div class="voice">
    <section v-if="!live" class="card">
      <p class="hint" data-testid="voice-demo">{{ tr('vo.demo') }}</p>
    </section>

    <template v-else>
      <section class="card" :aria-label="tr('vo.services')">
        <h2>{{ tr('vo.services') }}</h2>
        <p class="hint">
          {{ tr('vo.intro') }}
        </p>
        <p v-if="loadError" class="err" role="alert">{{ loadError }}</p>
        <p v-else-if="loaded && !services.length" class="hint" data-testid="voice-none">{{ tr('vo.none') }}</p>
        <ul v-else class="list">
          <li v-for="s in services" :key="s.id" :data-service="s.id">
            <div class="what">
              <span class="name">{{ s.name }}</span>
              <span class="addr">{{ s.bundled ? "Built in · offline" : `${s.host}:${s.port}` }}</span>
              <details v-if="s.bundled && s.voices"><summary>Voice credits and licenses</summary><p v-for="v in s.voices" :key="v.id" class="hint"><a :href="v.url" target="_blank" rel="noopener noreferrer">{{ v.id }} · {{ v.attribution }}</a> — {{ v.license }}<strong v-if="v.license.includes('NC')"> · Noncommercial use only</strong></p></details>
              <span v-for="o in offers(s.info)" :key="o.label + o.text" class="offer"><b>{{ o.label }}:</b> {{ o.text }}</span>
              <span v-if="s.problem" class="err"><Icon name="alert" :size="14" /> {{ s.problem }}</span>
              <span v-if="s.entities?.satellite" class="sat-state" data-testid="satellite-state">
                {{ satelliteState(stateOf(s.entities.satellite)?.state, muted(s)) }}<NewPip :ids="['voice-satellites', 'voice-timers']" />
              </span>
            </div>
            <div v-if="s.entities?.satellite" class="sat" :data-satellite="s.id">
              <label class="switch">
                <input type="checkbox" role="switch" :checked="muted(s)" :aria-busy="hass.pending(s.entities.mute ?? '') || undefined" @change="mute(s, ($event.target as HTMLInputElement).checked)" />
                <span class="track" aria-hidden="true"><span class="thumb"></span></span>
                <span>{{ tr('vo.mute') }}</span>
                <span class="busy-spinner" :class="{ on: hass.pending(s.entities.mute ?? '') }" aria-hidden="true" />
              </label>
              <label class="field">
                <span>{{ tr('vo.assistant') }} <span class="busy-spinner" :class="{ on: hass.pending(s.entities.pipeline ?? '') }" aria-hidden="true" /></span>
                <select class="input" :value="stateOf(s.entities.pipeline)?.state ?? 'preferred'" :aria-busy="hass.pending(s.entities.pipeline ?? '') || undefined" @change="choose(s, $event)">
                  <option v-for="o in assistants(s)" :key="o" :value="o">{{ o === 'preferred' ? tr('vo.preferred_pl') : o }}</option>
                </select>
              </label>
              <button type="button" class="btn btn-small" @click="ui.openEntity(s.entities.satellite!)">{{ tr('vo.room') }}</button>
            </div>
            <button v-busy="busy === s.id" type="button" class="btn btn-small" @click="check(s)"><Icon name="restart" :size="16" />{{ tr('vo.check') }}</button>
            <button v-if="!s.bundled" v-busy="work.is(`remove:${s.id}`)" type="button" class="icon-btn" :aria-label="tr('vo.remove_x', { name: s.name })" @click="work.run(`remove:${s.id}`, () => remove(s))"><Icon name="trash" :size="18" /></button>
          </li>
        </ul>
      </section>

      <section class="card" :aria-label="tr('vo.add_title')">
        <h2>{{ tr('vo.add_title') }}</h2>
        <form class="add" @submit.prevent="add()">
          <label class="field grow">
            <span>{{ tr('vo.host') }}</span>
            <input v-model="host" class="input" maxlength="253" placeholder="192.168.1.20" spellcheck="false" autocapitalize="off" data-testid="voice-host" />
          </label>
          <label class="field port">
            <span>{{ tr('vo.port') }}</span>
            <input v-model="port" class="input" inputmode="numeric" maxlength="5" data-testid="voice-port" />
          </label>
          <button v-busy="adding === 'form'" type="submit" class="btn btn-primary" :disabled="(!host.trim() || !portOf(port)) && adding !== 'form'" data-testid="voice-add"><Icon name="plus" :size="18" />{{ tr('ed.add') }}</button>
        </form>
        <p class="hint">{{ usualPorts }}</p>
        <div class="look">
          <button v-busy="looking" type="button" class="btn" data-testid="voice-look" @click="look"><Icon name="search" :size="16" />{{ tr('vo.look') }}</button>
          <span v-if="found && !found.length" class="hint">{{ tr('vo.none_found') }}</span>
        </div>
        <ul v-if="found?.length" class="list">
          <li v-for="f in found" :key="`${f.host}:${f.port}`">
            <div class="what">
              <span class="name">{{ f.name }}</span>
              <span class="addr">{{ f.host }}:{{ f.port }}</span>
            </div>
            <span v-if="f.added" class="hint">{{ tr('vo.added') }}</span>
            <button v-else v-busy="adding === `${f.host}:${f.port}`" type="button" class="btn btn-small" @click="add(f.host, f.port, `${f.host}:${f.port}`)"><Icon name="plus" :size="16" />{{ tr('ed.add') }}</button>
          </li>
        </ul>
      </section>

      <section v-if="speakers.length" class="card" :aria-label="tr('vo.try_aria')">
        <h2>{{ tr('vo.try_title') }}</h2>
        <p class="hint">{{ listeners.length ? tr('vo.try_hint') : tr('vo.try_hint_tts') }}</p>
        <form class="add" @submit.prevent="tryIt">
          <label class="field grow">
            <span>{{ tr('vo.sentence') }}</span>
            <input v-model="sentence" class="input" maxlength="200" data-testid="voice-sentence" />
          </label>
          <label v-if="speakers.length > 1" class="field">
            <span>{{ tr('vo.said_by') }}</span>
            <select v-model="tts" class="input">
              <option value="">{{ speakers[0]!.name }}</option>
              <option v-for="s in speakers.slice(1)" :key="s.id" :value="s.id">{{ s.name }}</option>
            </select>
          </label>
          <label v-if="speakerVoices.length > 1" class="field">
            <span>{{ tr('vo.voice') }}</span>
            <select v-model="voice" class="input" data-testid="voice-try-voice">
              <option value="">{{ tr('vo.default_voice') }}</option>
              <option v-for="v in speakerVoices" :key="v" :value="v">{{ v }}</option>
            </select>
          </label>
          <label v-if="listeners.length > 1" class="field">
            <span>{{ tr('vo.heard_by') }}</span>
            <select v-model="asr" class="input">
              <option value="">{{ listeners[0]!.name }}</option>
              <option v-for="s in listeners.slice(1)" :key="s.id" :value="s.id">{{ s.name }}</option>
            </select>
          </label>
          <button v-busy="trying" type="submit" class="btn btn-primary" :disabled="!sentence.trim() && !trying" data-testid="voice-try"><Icon name="speaker" :size="18" />{{ tr('vo.try') }}</button>
        </form>
        <!-- Laid out before the first try and kept through each one, with every label it can show stacked in one
             place (.swap), so trying, playing and finishing never move anything on the page. -->
        <div class="tried" :class="{ unset: !tried, stale: trying }" role="status" :aria-busy="trying" data-testid="voice-tried">
          <span v-if="listeners.length" :class="{ off: tried?.heard == null }"><b>{{ tr('vo.heard') }}</b> {{ tried?.heard ? tr('vo.quoted', { text: tried.heard }) : tr('vo.nothing') }}</span>
          <div class="player">
            <button type="button" class="btn btn-small" :disabled="!tried || trying" :data-testid="playing ? 'voice-stop' : 'voice-play'" @click="playing ? stop() : play()">
              <span class="swap">
                <span :class="{ off: !playing }"><Icon name="stop" :size="16" />{{ tr('vo.stop') }}</span>
                <span :class="{ off: playing || played }"><Icon name="play" :size="16" />{{ tr('vo.play', { seconds: num(tried?.seconds ?? 0, 1) }) }}</span>
                <span :class="{ off: playing || !played }"><Icon name="play" :size="16" />{{ tr('vo.play_again', { seconds: num(tried?.seconds ?? 0, 1) }) }}</span>
              </span>
            </button>
            <div class="meter" role="progressbar" :aria-label="tr('vo.playback')" aria-valuemin="0" aria-valuemax="100" :aria-valuenow="Math.round(progress * 100)">
              <span :class="{ on: playing }" :style="{ width: `${progress * 100}%` }"></span>
            </div>
            <span class="hint swap" data-testid="voice-play-state">
              <span :class="{ off: !playing }">{{ tr('vo.playing') }}</span>
              <span :class="{ off: playing || !played }">{{ tr('vo.played') }}</span>
            </span>
          </div>
        </div>
      </section>
      <section v-else-if="loaded && services.length" class="card" :aria-label="tr('vo.try_aria')">
        <p class="hint">{{ tr('vo.need_both') }}</p>
      </section>

      <section class="card" :aria-label="tr('vo.pipelines')">
        <div class="head">
          <h2>{{ tr('vo.pipelines') }}<NewPip id="voice-media" /></h2>
          <button v-busy="work.is('add-pipeline')" type="button" class="btn btn-small" data-testid="pipeline-add" @click="work.run('add-pipeline', addPipeline)"><Icon name="plus" :size="16" />{{ tr('vo.add_pl') }}</button>
        </div>
        <p class="hint">
          {{ tr('vo.pl_hint') }}
        </p>
        <p v-if="pipelineError" class="err" role="alert">{{ pipelineError }}</p>
        <label class="switch">
          <input v-model="speakAnswers" type="checkbox" role="switch" :disabled="!preferredSpeaks && !speakAnswers" data-testid="voice-speak" />
          <span class="track" aria-hidden="true"><span class="thumb"></span></span>
          <span>{{ tr('vo.speak') }}<NewPip id="voice-speak" /></span>
        </label>
        <p v-if="!preferredSpeaks" class="hint">{{ tr('vo.speak_need') }}</p>
        <ul class="list">
          <li v-for="p in pipelines" :key="p.id" class="pipeline" :data-pipeline="p.id">
            <div class="fields">
              <label class="field">
                <span>{{ tr('nd.name') }}</span>
                <input class="input" :value="p.name" maxlength="64" @change="change(p, 'name', $event)" />
              </label>
              <label class="field">
                <span>{{ tr('vo.language') }}</span>
                <select class="input" :value="p.language" @change="change(p, 'language', $event)">
                  <option v-for="l in languages" :key="l" :value="l">{{ l }}</option>
                  <option v-if="!languages.includes(p.language)" :value="p.language">{{ p.language }}</option>
                </select>
              </label>
              <label class="field">
                <span>{{ tr('vo.k_asr') }}</span>
                <select class="input" :value="p.stt_engine ?? ''" data-testid="pipeline-stt" @change="change(p, 'stt_engine', $event)">
                  <option value="">{{ tr('vo.none_typed') }}</option>
                  <option v-for="c in sttChoices" :key="c.id" :value="c.id">{{ c.name }}</option>
                </select>
              </label>
              <label class="field">
                <span>{{ tr('vo.k_tts') }}</span>
                <select class="input" :value="p.tts_engine ?? ''" data-testid="pipeline-tts" @change="change(p, 'tts_engine', $event)">
                  <option value="">{{ tr('vo.none_text') }}</option>
                  <option v-for="c in ttsChoices" :key="c.id" :value="c.id">{{ c.name }}</option>
                </select>
              </label>
              <label v-if="p.tts_engine" class="field">
                <span>{{ tr('vo.voice') }}</span>
                <select class="input" :value="p.tts_voice ?? ''" @change="change(p, 'tts_voice', $event)">
                  <option value="">{{ tr('vo.own_choice') }}</option>
                  <option v-for="v in voicesFor(services, p.tts_engine)" :key="v" :value="v">{{ voiceLabel(p.tts_engine, v) }}</option>
                </select>
              </label>
            </div>
            <div class="row">
              <span class="hint">{{ pipelineLine(p, services) }}</span>
              <span class="busy-spinner" :class="{ on: changing.has(p.id) }" aria-hidden="true" />
              <span v-if="preferred === p.id" class="badge" data-testid="pipeline-preferred">{{ tr('vo.preferred') }}</span>
              <button v-else v-busy="work.is(`prefer:${p.id}`)" type="button" class="btn btn-small" @click="work.run(`prefer:${p.id}`, () => prefer(p))">{{ tr('vo.prefer') }}</button>
              <button v-if="preferred !== p.id" v-busy="work.is(`delete:${p.id}`)" type="button" class="icon-btn" :aria-label="tr('hp.delete_x', { name: p.name })" @click="work.run(`delete:${p.id}`, () => removePipeline(p))"><Icon name="trash" :size="18" /></button>
            </div>
          </li>
        </ul>
      </section>

      <VoiceBrain />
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
  font-weight: var(--weight-label);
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
  border-radius: var(--radius-pill);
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
  border-radius: var(--radius-pill);
  background: var(--control-off);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--control-edge);
  transition: background-color 160ms, box-shadow 160ms;
}
.thumb {
  position: absolute;
  top: 3px;
  left: 3px;
  width: 22px;
  height: 22px;
  border-radius: var(--radius-dot);
  background: var(--control-knob);
  transition: transform 180ms var(--ease-spring);
}
.switch:has(input:disabled) {
  opacity: 0.5;
  cursor: default;
}
.switch input:checked + .track {
  background: var(--switch-on-bg);
  box-shadow: inset 0 0 0 var(--control-edge-w, 0px) var(--switch-on-edge), var(--control-glow, 0 0 transparent);
}
.switch input:checked + .track .thumb {
  transform: translateX(18px);
  background: var(--switch-on-knob);
  box-shadow: var(--knob-glow, none);
}
.switch input:focus-visible + .track {
  outline: var(--focus-w, 2.5px) var(--focus-style, solid) var(--focus);
  outline-offset: 3px;
}
.tried {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  transition: opacity 0.15s;
}
/* Room kept for the result before there is one. */
.tried.unset {
  visibility: hidden;
}
.tried.stale {
  opacity: 0.5;
}
/* Every label a control can show, in one grid cell: it is as wide as the widest, whichever shows. */
.swap {
  display: inline-grid;
}
.swap > * {
  grid-area: 1 / 1;
  display: inline-flex;
  align-items: center;
  gap: 0.5em;
}
.off {
  visibility: hidden;
}
.player {
  display: flex;
  align-items: center;
  gap: 12px;
  flex: 1;
  min-width: 240px;
}
.meter {
  flex: 1;
  height: 6px;
  border-radius: 3px;
  background: var(--border);
  overflow: hidden;
}
.meter span {
  display: block;
  height: 100%;
  background: var(--accent);
  transition: width 0.25s linear;
}
.meter span.on {
  animation: pulse 1.2s ease-in-out infinite;
}
@keyframes pulse {
  50% {
    opacity: 0.6;
  }
}
@media (prefers-reduced-motion: reduce) {
  .meter span,
  .meter span.on {
    transition: none;
    animation: none;
  }
}
</style>
