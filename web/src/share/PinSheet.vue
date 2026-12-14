<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Sheet from '@/components/Sheet.vue'
import Icon from '@/components/Icon.vue'
import { useUi } from '@/stores/ui'
import { t } from '@/i18n'

// A share link's PIN, asked for before a lock, alarm or door is used.
const ui = useUi()
const pin = ref('')
const ask = computed(() => ui.pinAsk)
const valid = computed(() => /^\d{4,8}$/.test(pin.value))

watch(ask, () => (pin.value = ''))

function onInput(e: Event) {
  pin.value = (e.target as HTMLInputElement).value.replace(/\D/g, '').slice(0, 8)
}
function submit() {
  if (valid.value) ask.value?.resolve(pin.value)
}
function cancel() {
  ask.value?.resolve(null)
}
</script>

<template>
  <Sheet :open="!!ask" labelledby="pin-title" width="380px" @close="cancel">
    <form class="pin" @submit.prevent="submit">
      <span class="badge" aria-hidden="true"><Icon name="lock" :size="22" /></span>
      <h2 id="pin-title">{{ t('pin.title') }}</h2>
      <p class="what">{{ ask?.title }}</p>
      <input
        class="input code"
        :value="pin"
        inputmode="numeric"
        autocomplete="off"
        maxlength="8"
        :aria-label="t('pin.label')"
        :aria-invalid="!!ask?.error"
        aria-describedby="pin-help"
        data-autofocus
        @input="onInput"
      />
      <p id="pin-help" :class="ask?.error ? 'err' : 'help'" role="status">
        {{ ask?.error ?? t('pin.help') }}
      </p>
      <div class="row">
        <button class="btn btn-ghost" type="button" @click="cancel">{{ t('gen.cancel') }}</button>
        <button class="btn btn-primary" type="submit" :disabled="!valid">{{ t('pin.confirm') }}</button>
      </div>
    </form>
  </Sheet>
</template>

<style scoped>
.pin {
  display: grid;
  gap: 12px;
  padding: 24px;
  justify-items: center;
  text-align: center;
}
.badge {
  display: grid;
  place-items: center;
  width: 48px;
  height: 48px;
  border-radius: var(--radius-dot);
  background: var(--surface-2);
  color: var(--accent);
}
h2 {
  font-size: var(--t-xl);
}
.what {
  font-weight: var(--weight-strong);
}
.code {
  max-width: 220px;
  text-align: center;
  font-size: 1.6rem;
  letter-spacing: 0.4em;
  font-variant-numeric: tabular-nums;
}
.help,
.err {
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.err {
  color: var(--danger);
  font-weight: var(--weight-strong);
}
.row {
  display: flex;
  gap: 10px;
  justify-content: center;
  width: 100%;
}
.row .btn {
  flex: 1;
}
</style>
