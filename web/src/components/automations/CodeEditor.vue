<script setup lang="ts">
// A monospace text editor for an automation, script or scene as JSON or YAML: line numbers, Tab
// indents by two spaces (Esc first lets Tab leave the box), and a mistake shown under it with a
// button that puts the cursor where it is. YAML gets a copy button.
import { computed, ref } from 'vue'
import CopyButton from '@/components/settings/CopyButton.vue'
import type { CodeError } from '@/automations/codeView'
import { t } from '@/i18n'

const props = defineProps<{ modelValue: string; label: string; error: CodeError | null; format: 'json' | 'yaml' }>()
const emit = defineEmits<{ 'update:modelValue': [string] }>()

const box = ref<HTMLTextAreaElement | null>(null)
const gutter = ref<HTMLElement | null>(null)
const lines = computed(() => props.modelValue.split('\n').length)
const errorId = `code-error-${Math.random().toString(36).slice(2, 8)}`
let escaped = false

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    escaped = true
    return
  }
  const leave = escaped
  escaped = false
  if (e.key !== 'Tab' || e.shiftKey || e.ctrlKey || e.altKey || e.metaKey || leave) return
  e.preventDefault()
  const el = e.target as HTMLTextAreaElement
  // insertText keeps the browser's undo; where it isn't there, splice the text in.
  if (typeof document.execCommand === 'function' && document.execCommand('insertText', false, '  ')) return
  const { selectionStart: a, selectionEnd: b, value } = el
  el.value = value.slice(0, a) + '  ' + value.slice(b)
  el.selectionStart = el.selectionEnd = a + 2
  emit('update:modelValue', el.value)
}

function sync() {
  if (gutter.value && box.value) gutter.value.scrollTop = box.value.scrollTop
}

/** Put the cursor where the mistake is. */
function goTo() {
  const el = box.value
  const at = props.error
  if (!el || !at?.line) return
  const before = props.modelValue.split('\n').slice(0, at.line - 1)
  const offset = before.reduce((n, l) => n + l.length + 1, 0) + Math.max(0, (at.col ?? 1) - 1)
  el.focus()
  el.setSelectionRange(offset, offset)
}
</script>

<template>
  <div class="code-editor">
    <div class="frame" :class="{ invalid: !!error }">
      <div ref="gutter" class="gutter mono" aria-hidden="true" :style="{ width: `calc(${String(lines).length + 1}ch + 8px)` }">
        <span v-for="n in lines" :key="n" :class="{ at: error?.line === n }">{{ n }}</span>
      </div>
      <textarea
        ref="box"
        class="input mono code"
        :data-format="format"
        spellcheck="false"
        autocapitalize="off"
        autocomplete="off"
        wrap="off"
        :value="modelValue"
        :aria-label="label"
        :aria-invalid="!!error"
        :aria-describedby="error ? errorId : undefined"
        @input="emit('update:modelValue', ($event.target as HTMLTextAreaElement).value)"
        @keydown="onKey"
        @scroll="sync"
      ></textarea>
    </div>
    <p v-if="error" :id="errorId" class="bad" role="alert">
      <template v-if="error.line">
        <button type="button" class="link" @click="goTo">{{ t('code.at', { line: error.line, col: error.col ?? 1 }) }}</button>
      </template>
      {{ t(format === 'yaml' ? 'code.bad_yaml' : 'ed.bad_json', { error: error.message }) }}
    </p>
    <div v-if="format === 'yaml'" class="actions">
      <CopyButton :text="modelValue" :label="t('code.copy_yaml')" small />
      <span class="help">{{ t('code.yaml_hint') }}</span>
    </div>
  </div>
</template>

<style scoped>
.code-editor {
  display: grid;
  gap: 8px;
  min-width: 0;
}
.frame {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  min-height: 60vh;
}
.gutter {
  overflow: hidden;
  display: flex;
  flex-direction: column;
  /* Its many lines mustn't stretch the box: it takes the textarea's height and scrolls with it. */
  contain: size;
  box-sizing: border-box;
  padding: 13.5px 8px 13.5px 0;
  text-align: right;
  color: var(--ink-muted);
  font-size: var(--t-s);
  line-height: 1.5;
  user-select: none;
}
.gutter span.at {
  color: var(--danger);
  font-weight: 700;
}
.code {
  min-height: 60vh;
  line-height: 1.5;
  tab-size: 2;
  white-space: pre;
  overflow: auto;
  resize: vertical;
}
.invalid .code {
  border-color: var(--danger);
}
.bad {
  margin: 0;
  color: var(--danger);
  font-size: var(--t-s);
}
.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px 12px;
}
.actions .help {
  margin: 0;
}
.link {
  background: none;
  border: 0;
  padding: 0;
  color: inherit;
  font: inherit;
  font-weight: 600;
  text-decoration: underline;
  cursor: pointer;
}
</style>
