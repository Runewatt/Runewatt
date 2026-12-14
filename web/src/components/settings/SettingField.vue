<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import CopyButton from './CopyButton.vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { t } from '@/i18n'
import { markSeen, NEW_SETTINGS } from '@/news'
import { display, parse, sameValue, type Setting, type SettingValue } from '@/settings/model'
import { useServerSettings } from '@/stores/settings'
import { vBusy } from '@/composables/busy'

const props = defineProps<{ setting: Setting; pending: boolean }>()
const store = useServerSettings()

const id = computed(() => `set-${props.setting.key}`)
const k = computed(() => props.setting.kind)
const isList = computed(() => ['ip_list', 'host_list', 'lines'].includes(k.value.type))
/** Written, never read back: the field stays empty and says whether one is saved. */
const isSecret = computed(() => k.value.type === 'secret')
// Some credentials are intentionally readable so they can be copied to devices.
const sensitive = computed(() => isSecret.value || (k.value.type === 'text' &&
  (k.value.format === 'password' || /(?:^|_)(?:password|secret|token|api_key|private_key)(?:$|_)/.test(props.setting.key))))
const revealed = ref(false)
watch(() => [props.setting.key, props.setting.value], () => { revealed.value = false })

const toText = (v: SettingValue) => (Array.isArray(v) ? v.join('\n') : String(v))
const draft = ref<string>(toText(props.setting.value))
watch(
  () => props.setting.value,
  (v) => {
    draft.value = toText(v)
    error.value = null
  },
)

const error = ref<string | null>(null)
const justSaved = ref(false)
let savedTimer: ReturnType<typeof setTimeout> | undefined

async function send(value: SettingValue | null) {
  if (busy.value) return
  const msg = await store.update({ [props.setting.key]: value })
  if (msg) {
    error.value = msg
    return
  }
  error.value = null
  if (isSecret.value) draft.value = ''
  const news = NEW_SETTINGS[props.setting.key]
  if (news) markSeen(news)
  justSaved.value = true
  clearTimeout(savedTimer)
  savedTimer = setTimeout(() => (justSaved.value = false), 1800)
}

/** Coordinates are pasted far more than typed: a paste that reads as a place is saved at once. */
function onPaste(e: ClipboardEvent) {
  if (k.value.type !== 'coordinates') return
  const text = e.clipboardData?.getData('text') ?? ''
  if (!parse(text, k.value).ok) return
  e.preventDefault()
  draft.value = text
  commit(text)
}

function commit(raw: string | boolean) {
  // Leaving a secret's field empty keeps the saved one; Remove clears it.
  if (isSecret.value && String(raw).trim() === '') {
    error.value = null
    return
  }
  const r = parse(raw, k.value)
  if (!r.ok) {
    error.value = r.error
    return
  }
  if (sameValue(r.value, props.setting.value)) {
    error.value = null
    draft.value = toText(props.setting.value)
    return
  }
  void send(r.value)
}

const busy = computed(() => store.saving.has(props.setting.key))
const showDefault = computed(() => !sensitive.value && !sameValue(props.setting.value, props.setting.default))
const defaultText = computed(() => {
  if (sensitive.value) return '••••••••••••'
  const d = props.setting.default
  if ((Array.isArray(d) && d.length === 0) || d === '') return t('sf.none')
  const text = display(d, k.value).replace(/\n/g, ', ')
  return props.setting.unit && typeof d === 'number' ? `${text} ${props.setting.unit}` : text
})
const placeholder = computed(() => {
  switch (k.value.type) {
    case 'ip':
      return t('ce.none')
    case 'ip_list':
      return t('sf.ph_ips')
    case 'host_list':
      return t('sf.ph_hosts')
    case 'lines':
      return t('sf.ph_lines')
    case 'coordinates':
      return t('sf.ph_coords', { example: '52.37313, 4.89031' })
    case 'secret':
      // Short enough for a phone; the help says how to replace or remove it.
      return props.setting.saved ? t('sf.ph_saved') : t('sf.ph_paste')
    default:
      return ''
  }
})
const step = computed(() => (k.value.type === 'float' ? 'any' : '1'))
const describedBy = computed(() => [props.setting.help && `${id.value}-help`, error.value && `${id.value}-err`].filter(Boolean).join(' ') || undefined)
</script>

<template>
  <div :id="`setting-${setting.key}`" tabindex="-1" class="setting" :class="{ invalid: error }" :data-key="setting.key">
    <div class="top">
      <label :for="id" class="label">{{ setting.label }}</label>
      <NewPip v-if="NEW_SETTINGS[setting.key]" :id="NEW_SETTINGS[setting.key]" />
      <span v-if="setting.applies === 'plugins'" class="pill" :title="t('sf.plugins_t')">{{ t('sf.plugins') }}</span>
      <span v-else-if="pending" class="pill pill-warn">{{ t('sf.restart') }}</span>
      <span v-else-if="setting.applies === 'restart'" class="pill">{{ t('sf.after_restart') }}</span>
      <span class="status" aria-live="polite">
        <span v-if="busy"><span class="busy-spinner on" aria-hidden="true" /> {{ t('eg.saving') }}</span>
        <span v-else-if="justSaved" class="ok"><Icon name="check" :size="14" />{{ t('ed.saved') }}</span>
      </span>
    </div>

    <div class="control">
      <label v-if="k.type === 'bool'" class="switch">
        <input data-1p-ignore :id="id" type="checkbox" role="switch" :checked="Boolean(setting.value)" :aria-busy="busy || undefined" :aria-describedby="describedBy" @change="commit(($event.target as HTMLInputElement).checked)" />
        <span class="track" aria-hidden="true"><span class="thumb"></span></span>
        <span class="state">{{ setting.value ? t('ce.on') : t('sf.off') }}</span>
      </label>

      <select data-1p-ignore v-else-if="k.type === 'choice'" :id="id" class="input" :value="setting.value" :aria-busy="busy || undefined" :aria-describedby="describedBy" @change="commit(($event.target as HTMLSelectElement).value)">
        <option v-for="c in k.choices" :key="c.value" :value="c.value">{{ c.label }}</option>
      </select>

      <textarea data-1p-ignore
        v-else-if="isList"
        :id="id"
        v-model="draft"
        class="input list"
        rows="3"
        spellcheck="false"
        :placeholder="placeholder"
        :aria-describedby="describedBy"
        :aria-invalid="Boolean(error)"
        @change="commit(draft)"
      ></textarea>

      <div v-else class="with-unit">
        <input data-1p-ignore
          :id="id"
          v-model="draft"
          class="input"
          :type="k.type === 'int' || k.type === 'float' ? 'number' : sensitive ? (revealed ? 'text' : 'password') : k.type === 'text' && k.format === 'url' ? 'url' : 'text'"
          autocomplete="off"
          :min="k.type === 'int' || k.type === 'float' ? k.min : undefined"
          :max="k.type === 'int' || k.type === 'float' ? k.max : undefined"
          :step="k.type === 'int' || k.type === 'float' ? step : undefined"
          :maxlength="k.type === 'text' || k.type === 'secret' ? k.max_len : undefined"
          :placeholder="placeholder"
          :inputmode="k.type === 'ip' ? 'decimal' : undefined"
          spellcheck="false"
          :aria-describedby="describedBy"
          :aria-invalid="Boolean(error)"
          @change="commit(draft)"
          @keydown.enter="commit(draft)"
          @paste="onPaste"
        />
        <button v-if="sensitive" type="button" class="btn btn-small btn-ghost" :aria-label="t(revealed ? 'secret.hide' : 'secret.show', { name: setting.label })" :aria-pressed="revealed" :aria-controls="id" @click="revealed = !revealed">
          <Icon :name="revealed ? 'eye-off' : 'eye'" :size="18" />
        </button>
        <CopyButton v-if="sensitive && !isSecret && draft" :text="draft" small />
        <span v-if="setting.unit" class="unit">{{ setting.unit }}</span>
      </div>

      <button v-if="setting.saved && isSecret" v-busy="busy" type="button" class="btn btn-ghost btn-small reset" :title="t('sf.remove_saved', { name: setting.label.toLowerCase() })" @click="send(null)">
        <Icon name="trash" :size="16" />{{ t('ap.remove') }}
      </button>
      <button v-else-if="setting.saved" v-busy="busy" type="button" class="btn btn-ghost btn-small reset" :title="t('sf.back_to', { value: defaultText })" @click="send(null)">
        <Icon name="undo" :size="16" />{{ t('gen.reset') }}
      </button>
    </div>

    <p v-if="error" :id="`${id}-err`" class="err" role="alert">{{ error }}</p>
    <p v-if="setting.notice" class="notice" role="status" data-testid="setting-notice"><Icon name="alert" :size="16" />{{ setting.notice }}</p>
    <p v-if="setting.help" :id="`${id}-help`" class="help">{{ setting.help }}</p>
    <p v-if="showDefault" class="default">{{ t('sf.default', { value: defaultText }) }}</p>
  </div>
</template>

<style scoped>
.setting {
  display: grid;
  gap: 6px;
  padding: 16px 0;
  border-top: 1px solid var(--line);
}
.setting:first-of-type {
  border-top: none;
  padding-top: 4px;
}
.top {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.label {
  font-weight: var(--weight-strong);
}
.status {
  margin-left: auto;
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.status .ok {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--on);
}
.control {
  display: flex;
  align-items: flex-start;
  gap: 8px;
}
.control > .input,
.with-unit {
  flex: 1;
  max-width: 460px;
}
.with-unit {
  display: flex;
  align-items: center;
  gap: 8px;
}
/* The input keeps one width whatever its unit says, so fields line up down the page. */
.with-unit > .input { min-width: 0; flex: 0 1 14rem; }
.with-unit > button { flex-shrink: 0; }
.unit {
  color: var(--ink-muted);
  font-size: var(--t-s);
  white-space: nowrap;
}
.input.list {
  min-height: 84px;
}
.invalid .input {
  border-color: var(--danger);
}
.reset {
  min-height: 46px;
}
.help,
.default {
  margin: 0;
  font-size: var(--t-s);
  color: var(--ink-muted);
  max-width: 68ch;
}
.default {
  font-size: var(--t-xs);
}
.notice {
  display: flex;
  gap: 8px;
  align-items: flex-start;
  margin: 0;
  padding: 8px 10px;
  border-radius: var(--radius-s);
  background: var(--warn-soft);
  color: var(--ink);
  font-size: var(--t-s);
  max-width: 68ch;
}
.notice :deep(svg) {
  flex: none;
  margin-top: 2px;
  color: var(--warn);
}
.err {
  margin: 0;
  font-size: var(--t-s);
  color: var(--danger);
  font-weight: var(--weight-strong);
}

.switch {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  min-height: 46px;
  cursor: pointer;
}
.switch input {
  position: absolute;
  opacity: 0;
  width: 1px;
  height: 1px;
}
.track {
  position: relative;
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
.state {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
</style>
