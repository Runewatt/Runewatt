<script setup lang="ts">
// The fields a script takes, as a small form: each field's control comes from its selector, and
// it starts with the field's default.
import { ref } from 'vue'
import Icon from '@/components/Icon.vue'
import type { ScriptDoc } from '@/scripts/types'
import { fieldList, inputFor, runData, selectOptions, startingValues } from '@/scripts/model'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'

const props = defineProps<{ doc: ScriptDoc; busy?: boolean }>()
const emit = defineEmits<{ run: [Record<string, unknown>]; cancel: [] }>()
const hass = useHass()

const values = ref<Record<string, unknown>>(startingValues(props.doc))
const error = ref('')
const fields = fieldList(props.doc)
const uid = Math.random().toString(36).slice(2, 8)

function submit() {
  if (props.busy) return
  try {
    error.value = ''
    emit('run', runData(props.doc, values.value))
  } catch (e) {
    error.value = e instanceof Error ? e.message : String(e)
  }
}
</script>

<template>
  <form class="runform" @submit.prevent="submit">
    <datalist :id="`ents-${uid}`">
      <option v-for="e in hass.entityList" :key="e.entity_id" :value="e.entity_id">{{ e.attributes.friendly_name }}</option>
    </datalist>
    <div v-for="f in fields" :key="f.key" class="field">
      <label :for="`f-${uid}-${f.key}`">{{ f.label }}<span v-if="f.field.required" class="req" :aria-label="t('dx.required')">*</span></label>
      <input
        v-if="inputFor(f.field) === 'boolean'"
        :id="`f-${uid}-${f.key}`"
        :data-field="f.key"
        v-model="values[f.key]"
        type="checkbox"
        class="check"
      />
      <select v-else-if="inputFor(f.field) === 'select'" :id="`f-${uid}-${f.key}`" :data-field="f.key" v-model="values[f.key]" class="input">
        <option :value="undefined">—</option>
        <option v-for="o in selectOptions(f.field)" :key="o.value" :value="o.value">{{ o.label }}</option>
      </select>
      <textarea
        v-else-if="inputFor(f.field) === 'json'"
        :id="`f-${uid}-${f.key}`"
        :data-field="f.key"
        v-model="values[f.key] as string"
        class="input mono"
        rows="2"
        :placeholder="f.field.example !== undefined ? JSON.stringify(f.field.example) : '{}'"
      ></textarea>
      <input
        v-else
        :id="`f-${uid}-${f.key}`"
        :data-field="f.key"
        v-model="values[f.key]"
        class="input"
        :type="inputFor(f.field) === 'number' ? 'number' : 'text'"
        :list="inputFor(f.field) === 'entity' ? `ents-${uid}` : undefined"
        :placeholder="f.field.example !== undefined ? String(f.field.example) : ''"
      />
      <small v-if="f.field.description" class="help">{{ f.field.description }}</small>
    </div>
    <p v-if="error" class="bad" role="alert">{{ error }}</p>
    <div class="buttons">
      <button type="button" class="btn btn-small btn-ghost" @click="emit('cancel')">{{ t('gen.cancel') }}</button>
      <button v-busy="busy" type="submit" class="btn btn-small btn-primary"><Icon name="play" :size="14" filled />{{ t('sp.run') }}</button>
    </div>
  </form>
</template>

<style scoped>
.runform {
  display: grid;
  gap: 12px;
}
.field {
  display: grid;
  gap: 4px;
}
.field label {
  font-size: var(--t-s);
  font-weight: var(--weight-label);
}
.req {
  color: var(--danger, var(--accent));
  margin-left: 2px;
}
.check {
  width: 20px;
  height: 20px;
}
.help {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.bad {
  color: var(--danger, var(--accent));
  font-size: var(--t-s);
}
.mono {
  font-family: var(--font-mono, monospace);
}
.buttons {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}
</style>
