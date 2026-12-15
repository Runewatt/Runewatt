<script setup lang="ts">
// The card editor's extra for the to-do list card (CardSheet.vue): an admin can make a new shared
// list right here (a List helper, like the ones in Settings > Helpers) and the card shows it.
// Not a form of its own: it sits inside the card editor's form.
import { computed, onMounted, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { useAccounts } from '@/stores/accounts'
import type { Card } from './types'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const accounts = useAccounts()
const admin = computed(() => hass.mode !== 'share' && !!accounts.me?.is_admin)
onMounted(() => {
  if (!accounts.me) accounts.refresh().catch(() => {})
})

const making = ref(false)
const name = ref('')
const saving = ref(false)
/** The to-do lists there were before one was made, until the new one's entity shows up. */
const before = ref<Set<string> | null>(null)
const lists = () => hass.entityList.map((e) => e.entity_id).filter((id) => id.startsWith('todo.'))

async function create() {
  const n = name.value.trim()
  if (!n || saving.value) return
  saving.value = true
  // The entity's id can differ from the list's (when another has it), so the card takes the one
  // that's new.
  const had = new Set(lists())
  try {
    await hass.edit({ type: 'todo/create', name: n })
    before.value = had
    making.value = false
    name.value = ''
  } catch {
    // hass.edit has said why.
  } finally {
    saving.value = false
  }
}
watch(
  () => (before.value ? lists().find((id) => !before.value!.has(id)) : undefined),
  (id) => {
    if (!id) return
    props.card.entity = id
    before.value = null
  },
)
</script>

<template>
  <template v-if="admin">
    <button v-if="!making" class="btn btn-small btn-ghost" type="button" data-testid="todo-new-list" @click="making = true"><Icon name="plus" :size="15" /> {{ t('tdc.make') }}</button>
    <div v-else class="make" data-testid="todo-make">
      <label class="field"><span>{{ t('tdc.make_name') }}</span><input v-model="name" class="input" maxlength="60" :placeholder="t('tdc.make_ph')" @keydown.enter.prevent="create" /></label>
      <div class="acts">
        <button class="btn btn-small btn-ghost" type="button" @click="making = false">{{ t('gen.cancel') }}</button>
        <button v-busy="saving" class="btn btn-small btn-primary" type="button" :disabled="!name.trim()" @click="create">{{ t('tdc.make_btn') }}</button>
      </div>
    </div>
  </template>
</template>

<style scoped>
.make { display: grid; gap: 8px; padding: 10px; border: 1px solid var(--line); border-radius: var(--radius-s); }
.acts { display: flex; justify-content: flex-end; gap: 8px; }
</style>
