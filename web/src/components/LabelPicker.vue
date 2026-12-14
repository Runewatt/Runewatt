<script setup lang="ts">
// The labels something has, as chips, with a menu to add one (or make a new one). Labels are
// managed under Settings › Areas.
import { computed, ref } from 'vue'
import Icon from './Icon.vue'
import { t } from '@/i18n'
import { useHass } from '@/stores/hass'

// `busy`: the owner is saving a change; a spinner shows by the menu and more changes wait for it.
const props = defineProps<{ modelValue: string[]; disabled?: boolean; busy?: boolean }>()
const emit = defineEmits<{ 'update:modelValue': [labels: string[]] }>()
const hass = useHass()
const NEW = '\u0000new'

const byId = computed(() => new Map(hass.labels.map((l) => [l.label_id, l])))
const others = computed(() => [...hass.labels].filter((l) => !props.modelValue.includes(l.label_id)).sort((a, b) => a.name.localeCompare(b.name)))
const picked = ref('')
/** Making a new label, until the server answers. */
const creating = ref(false)
const working = computed(() => !!props.busy || creating.value)

async function choose(id: string) {
  picked.value = ''
  if (working.value) return
  if (id === NEW) {
    const name = window.prompt(t('lb.new_q'))?.trim()
    if (!name) return
    creating.value = true
    try {
      const made = await hass.edit<{ label_id: string }>({ type: 'config/label_registry/create', name })
      emit('update:modelValue', [...props.modelValue, made.label_id])
    } catch {
      /* toasted */
    } finally {
      creating.value = false
    }
    return
  }
  if (id) emit('update:modelValue', [...props.modelValue, id])
}

const drop = (id: string) => !working.value && emit('update:modelValue', props.modelValue.filter((l) => l !== id))
</script>

<template>
  <div class="labels" data-testid="label-picker">
    <ul v-if="modelValue.length" class="chips">
      <li v-for="id in modelValue" :key="id" class="chip" :data-label="id">
        <span class="dot" :style="byId.get(id)?.color ? { background: byId.get(id)!.color! } : undefined" aria-hidden="true"></span>
        <span class="name">{{ byId.get(id)?.name ?? id }}</span>
        <button type="button" class="x" :disabled="disabled || working" :aria-label="t('lb.take_off', { name: byId.get(id)?.name ?? id })" @click="drop(id)">
          <Icon name="close" :size="12" />
        </button>
      </li>
    </ul>
    <select v-model="picked" class="input add" :disabled="disabled" :aria-busy="working || undefined" :aria-label="t('lb.add')" data-testid="label-add" @change="choose(picked)">
      <option value="">{{ t('lb.add') }}</option>
      <option v-for="l in others" :key="l.label_id" :value="l.label_id">{{ l.name }}</option>
      <option :value="NEW">{{ t('lb.new') }}</option>
    </select>
    <span class="busy-spinner" :class="{ on: working }" aria-hidden="true" />
  </div>
</template>

<style scoped>
.labels {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
}
.chips {
  display: contents;
  list-style: none;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 32px;
  padding: 0 4px 0 10px;
  border-radius: var(--radius-pill);
  border: var(--outline);
  background: var(--surface-2);
  font-size: var(--t-s);
  max-width: 100%;
}
.name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.dot {
  flex: none;
  width: 10px;
  height: 10px;
  border-radius: var(--radius-dot);
  background: var(--ink-muted);
}
.x {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--ink-muted);
  cursor: pointer;
}
.x:hover {
  color: var(--ink);
  background: var(--surface-3);
}
.add {
  width: auto;
  min-width: 9em;
}
</style>
