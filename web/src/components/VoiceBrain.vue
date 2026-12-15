<script setup lang="ts">
import { onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { num, t } from '@/i18n'
import { vBusy } from '@/composables/busy'

// Settings › Voice: the local AI (docs/voice.md, "Local AI"). A language model the home runs
// itself, asked only about sentences voice doesn't know; it answers with sentences voice does,
// each checked as if said. `runewatt/voice/brain/*`, for admins. The key is never sent back:
// only whether there is one.

interface Brain { enabled: boolean, url: string, model: string, has_key: boolean, timeout: number }
interface Tried { ms: number, answer: string, models: string[] }

const hass = useHass()
const toasts = useToasts()

const brain = ref<Brain | null>(null)
const loadError = ref('')
const url = ref('')
const model = ref('')
const key = ref('')
const timeout = ref(30)
const busy = ref<'save' | 'test' | 'toggle' | 'key' | null>(null)
const tried = ref<Tried | null>(null)
const failed = ref('')

const why = (e: unknown) => (e instanceof Error ? e.message : String(e))
const send = <T,>(msg: Record<string, unknown> & { type: string }) => hass.conn!.sendMessagePromise<T>(msg)

function took(r: Partial<Brain> | null | undefined) {
  const b: Brain = {
    enabled: r?.enabled === true,
    url: typeof r?.url === 'string' ? r.url : '',
    model: typeof r?.model === 'string' ? r.model : '',
    has_key: r?.has_key === true,
    timeout: typeof r?.timeout === 'number' ? r.timeout : 30,
  }
  brain.value = b
  url.value = b.url
  model.value = b.model
  timeout.value = b.timeout
  key.value = ''
}

onMounted(async () => {
  try {
    took(await send<Brain>({ type: 'runewatt/voice/brain/get' }))
  } catch (e) {
    loadError.value = why(e)
  }
})

async function set(fields: Record<string, unknown>, what: NonNullable<typeof busy.value>): Promise<boolean> {
  busy.value = what
  try {
    took(await send<Brain>({ type: 'runewatt/voice/brain/set', ...fields }))
    return true
  } catch (e) {
    toasts.push(why(e), 'error')
    return false
  } finally {
    busy.value = null
  }
}

function fields() {
  const f: Record<string, unknown> = { url: url.value.trim(), model: model.value.trim(), timeout: Math.round(timeout.value) }
  if (key.value.trim()) f.api_key = key.value.trim()
  return f
}

async function save() {
  if (await set(fields(), 'save')) toasts.push(t('vb.saved'), 'success')
}

async function toggle(e: Event) {
  const box = e.target as HTMLInputElement
  if (!(await set({ ...fields(), enabled: box.checked }, 'toggle'))) box.checked = !!brain.value?.enabled
}

async function test() {
  if (!(await set(fields(), 'test'))) return
  busy.value = 'test'
  tried.value = null
  failed.value = ''
  try {
    tried.value = await send<Tried>({ type: 'runewatt/voice/brain/test' })
  } catch (e) {
    failed.value = why(e)
  } finally {
    busy.value = null
  }
}
</script>

<template>
  <section class="card" :aria-label="t('vb.title')" data-testid="voice-brain">
    <h2>{{ t('vb.title') }}<NewPip id="voice-brain" /></h2>
    <p class="hint">{{ t('vb.intro') }}</p>
    <p v-if="loadError" class="err" role="alert">{{ loadError }}</p>
    <template v-else-if="brain">
      <label class="switch">
        <input type="checkbox" role="switch" :checked="brain.enabled" :aria-busy="busy === 'toggle' || undefined" :disabled="!brain.enabled && (!url.trim() || !model.trim())" data-testid="brain-on" @change="toggle" />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        <span>{{ t('vb.on') }}</span>
        <span class="busy-spinner" :class="{ on: busy === 'toggle' }" aria-hidden="true" />
      </label>
      <form class="fields" @submit.prevent="save">
        <label class="field wide">
          <span>{{ t('vb.url') }}</span>
          <input v-model="url" class="input" maxlength="512" placeholder="http://192.168.1.20:11434/v1" spellcheck="false" autocapitalize="off" data-testid="brain-url" />
        </label>
        <label class="field">
          <span>{{ t('vb.model') }}</span>
          <input v-model="model" class="input" maxlength="128" placeholder="qwen3:8b" spellcheck="false" autocapitalize="off" list="brain-models" data-testid="brain-model" />
          <datalist id="brain-models">
            <option v-for="m in tried?.models ?? []" :key="m" :value="m" />
          </datalist>
        </label>
        <label class="field">
          <span>{{ t('vb.key') }}</span>
          <input v-model="key" class="input" type="password" maxlength="512" autocomplete="off" :placeholder="brain.has_key ? t('vb.key_saved') : ''" data-testid="brain-key" />
        </label>
        <label class="field narrow">
          <span>{{ t('vb.timeout') }}</span>
          <input v-model.number="timeout" class="input" type="number" min="5" max="120" step="1" data-testid="brain-timeout" />
        </label>
        <div class="row">
          <button v-busy="busy === 'save'" type="submit" class="btn btn-primary" data-testid="brain-save">{{ t('vb.save') }}</button>
          <button v-busy="busy === 'test'" type="button" class="btn" :disabled="!url.trim() || !model.trim()" data-testid="brain-test" @click="test"><Icon name="play" :size="16" />{{ t('vb.test') }}</button>
          <button v-if="brain.has_key" v-busy="busy === 'key'" type="button" class="btn" data-testid="brain-key-remove" @click="set({ api_key: null }, 'key')">{{ t('vb.key_remove') }}</button>
        </div>
      </form>
      <p class="hint">{{ t('vb.url_hint') }}</p>
      <p v-if="tried" class="ok" role="status" data-testid="brain-tried">{{ t('vb.answered', { ms: num(tried.ms) }) }}<template v-if="tried.answer"> “{{ tried.answer }}”</template></p>
      <p v-if="failed" class="err" role="alert" data-testid="brain-failed">{{ t('vb.failed', { error: failed }) }}</p>
      <p class="hint">{{ t('vb.privacy') }}</p>
    </template>
  </section>
</template>

<style scoped>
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
.ok {
  margin: 0;
  font-size: var(--t-s);
}
.fields {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 10px;
}
.fields .field {
  min-width: 160px;
  flex: 1;
}
.fields .wide {
  flex: 2 1 280px;
}
.fields .narrow {
  flex: 0 1 140px;
  min-width: 120px;
}
.row {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  width: 100%;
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
</style>
