<script setup lang="ts">
// Starting points an empty list offers (automations, scenes): each a card that opens the
// editor with the idea filled in, unsaved.
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { t } from '@/i18n'

defineProps<{
  ideas: { key: string; icon: string; title: string; detail: string }[]
  sub: string
  /** The editor's path; the idea goes along as `?idea=`. */
  path: string
  pip: string
  testid: string
}>()
</script>

<template>
  <section v-if="ideas.length" class="ideas" :aria-labelledby="`${testid}-h`" :data-testid="testid">
    <h2 :id="`${testid}-h`">{{ t('ai.title') }}<NewPip :id="pip" /></h2>
    <p class="sub">{{ sub }}</p>
    <ul>
      <li v-for="i in ideas" :key="i.key">
        <RouterLink class="idea" :to="{ path, query: { idea: i.key } }" :data-testid="`idea-${i.key}`">
          <span class="ico"><Icon :name="i.icon" :size="20" /></span>
          <span class="txt">
            <span class="title">{{ i.title }}</span>
            <span class="detail">{{ i.detail }}</span>
          </span>
          <span class="go">{{ t('ai.try') }}<Icon name="chevron" :size="16" /></span>
        </RouterLink>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.ideas {
  margin-top: 28px;
}
.ideas h2 {
  font-size: var(--t-l);
}
.ideas ul {
  list-style: none;
  margin: 14px 0 0;
  padding: 0;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 340px), 1fr));
  gap: 10px;
}
.idea {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  grid-template-rows: 1fr auto;
  column-gap: 12px;
  row-gap: 10px;
  height: 100%;
  padding: 14px 16px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: 1px solid var(--line);
  color: inherit;
  text-decoration: none;
  transition: border-color 0.15s;
}
.idea:hover {
  border-color: color-mix(in oklab, var(--accent) 55%, var(--line));
}
.idea .ico {
  display: grid;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: 50%;
  background: color-mix(in oklab, var(--accent) 14%, transparent);
  color: var(--accent);
}
.idea .txt {
  display: grid;
  gap: 3px;
  align-content: start;
}
.idea .title {
  font-weight: 650;
}
.idea .detail {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.idea .go {
  grid-column: 2;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--link);
  font-weight: 600;
  font-size: var(--t-s);
}
.sub {
  color: var(--ink-muted);
  margin-top: 6px;
  max-width: 62ch;
}
</style>
