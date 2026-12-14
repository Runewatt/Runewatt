<script setup lang="ts">
// A dashboard's welcome header (`hero`): a short line, "Welcome home, Sam." with the name in
// the theme's mark color, and a tagline. The greeting comes from the viewer's own name, so
// everyone sees their own; the two lines around it are the dashboard's plain text.
import { computed, inject, onMounted } from 'vue'
import { THEME_TEXT } from '@/themes/text'
import { useAccounts } from '@/stores/accounts'
import { useHass } from '@/stores/hass'
import { firstName } from './homeCards'
import type { Dashboard } from './types'
import { slotted, t } from '@/i18n'

const props = defineProps<{ dashboard: Dashboard }>()
const accounts = useAccounts()
const hass = useHass()
const text = inject(THEME_TEXT, undefined)

// A live server loads the account at sign-in (App.vue); the demo house only when asked.
onMounted(() => {
  if (!accounts.me && hass.mode === 'demo') accounts.refresh().catch(() => {})
})
// A share link has no person behind it: greet without a name.
const name = computed(() => (hass.mode === 'share' ? '' : firstName(accounts.me?.name)))
const greeting = computed(() => (name.value ? slotted(t('hero.welcome_name')) : [{ text: t('hero.welcome') }]))
const eyebrow = computed(() => props.dashboard.hero?.eyebrow ?? text?.value?.subtitle ?? '')
</script>

<template>
  <header class="welcome">
    <p v-if="eyebrow" class="eyebrow">{{ eyebrow }}</p>
    <h1 class="greet">
      <template v-for="(p, i) in greeting" :key="i"><span v-if="p.slot === 'name'" class="title-mark">{{ name }}</span><template v-else>{{ p.text }}</template></template>
    </h1>
    <p v-if="dashboard.hero?.tagline" class="tagline">{{ dashboard.hero.tagline }}</p>
  </header>
</template>

<style scoped>
.welcome {
  display: grid;
  gap: 10px;
  margin: 10px 0 34px;
}
.eyebrow {
  font-family: var(--label-font, var(--font-body));
  font-size: var(--t-s);
  font-weight: var(--weight-strong);
  letter-spacing: 0.2em;
  text-transform: uppercase;
  color: var(--ink-muted);
}
.greet {
  font-family: var(--font-display);
  /* A step heavier than the theme's headings: it's the page's one big line. */
  font-weight: min(900, calc(var(--display-weight, 650) + 100));
  letter-spacing: calc(var(--tracking, 0em) - 0.03em);
  font-size: clamp(2.1rem, 4.4vw, 3.2rem);
  line-height: 1.08;
  color: var(--ink);
}
.title-mark {
  color: var(--title-mark, inherit);
}
.tagline {
  font-size: var(--t-l);
  color: var(--ink-muted);
  max-width: 60ch;
}
</style>
