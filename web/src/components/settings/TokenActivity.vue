<script setup lang="ts">
import { onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import { useHass } from '@/stores/hass'
import { useTokens } from '@/stores/tokens'
import { VIA_LABEL, describeActivity, type ActivityEntry } from '@/tokens/activity'
import { entityName, relativeTime } from '@/utils/entity'

const props = defineProps<{ tokenId: string; tokenName: string }>()
const tokens = useTokens()
const hass = useHass()

/** null while loading; false when this server has no activity log. */
const entries = ref<ActivityEntry[] | null | false>(null)

async function load() {
  entries.value = null
  entries.value = (await tokens.activity(props.tokenId)) ?? false
}
onMounted(load)

function nameOf(id: string): string {
  const e = hass.entities[id]
  return e ? entityName(e) : id
}
</script>

<template>
  <section class="activity" :aria-label="`Recent activity of ${tokenName}`">
    <header>
      <h4>Recent activity</h4>
      <button class="btn btn-small btn-ghost" type="button" :aria-label="`Refresh activity of ${tokenName}`" @click="load"><Icon name="restart" :size="16" />Refresh</button>
    </header>
    <p v-if="entries === null" class="hint">Loading…</p>
    <p v-else-if="entries === false" class="hint">This server doesn't keep an activity log.</p>
    <p v-else-if="!entries.length" class="hint">Nothing since the server started.</p>
    <ol v-else class="entries">
      <li v-for="(e, i) in entries" :key="`${e.context_id}-${i}`" :class="{ followed: !e.direct }">
        <span class="what">{{ describeActivity(e, nameOf) }}</span>
        <span class="meta">
          <span v-if="!e.direct" title="Followed from the token's request, e.g. a plugin handling its call">as a result</span>
          <span>via {{ VIA_LABEL[e.actor.via] }}</span>
          <time :datetime="e.time">{{ relativeTime(e.time) }}</time>
        </span>
      </li>
    </ol>
  </section>
</template>

<style scoped>
.activity {
  display: grid;
  gap: 8px;
  padding-top: 12px;
  border-top: 1px solid var(--line);
}
header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
}
h4 {
  font-size: var(--t-s);
  font-weight: 700;
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.entries {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 2px;
  max-height: 280px;
  overflow: auto;
}
.entries li {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: 2px 16px;
  padding: 6px 8px;
  border-radius: var(--radius-s, 8px);
  font-size: var(--t-s);
}
.entries li:nth-child(odd) {
  background: var(--surface-2);
}
.entries li.followed .what {
  padding-left: 14px;
  color: var(--ink-muted);
}
.meta {
  display: flex;
  gap: 12px;
  color: var(--ink-muted);
  font-size: var(--t-xs);
  white-space: nowrap;
}
</style>
