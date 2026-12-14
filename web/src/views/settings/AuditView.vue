<script setup lang="ts">
// Settings › Audit log: every settings change, who made it and how, plus the server's starts
// and updates (the activity log's `change` and `system` entries; admins see all of them).
import { computed, onMounted, ref } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { t } from '@/i18n'
import { changedBy, describeActivity, type ActivityEntry } from '@/tokens/activity'
import { entityName, relativeTime } from '@/utils/entity'
import { vBusy } from '@/composables/busy'

const PAGE = 100
const hass = useHass()
const entries = ref<ActivityEntry[]>([])
/** Which button is fetching: the newest page or an older one. */
const loading = ref<'' | 'refresh' | 'older'>('')
const more = ref(false)
const error = ref('')
const onlyFailed = ref(false)
const shown = computed(() => (onlyFailed.value ? entries.value.filter((e) => e.ok === false) : entries.value))

async function fetchPage(before?: string) {
  if (!hass.conn || loading.value) return
  loading.value = before ? 'older' : 'refresh'
  error.value = ''
  try {
    const page = await hass.conn.sendMessagePromise<ActivityEntry[]>({ type: 'runewatt/activity/list', audit: true, limit: PAGE, ...(before ? { before } : {}) })
    entries.value = before ? [...entries.value, ...page] : page
    more.value = page.length === PAGE
  } catch (e) {
    error.value = e instanceof Error ? e.message : String((e as { message?: string })?.message ?? e)
  } finally {
    loading.value = ''
  }
}
const refresh = () => fetchPage()
const older = () => fetchPage(entries.value.at(-1)?.time)
onMounted(refresh)

function nameOf(id: string): string {
  const e = hass.entities[id]
  return e ? entityName(e) : id
}
</script>

<template>
  <section class="audit">
    <p class="hint">{{ t('audit.intro') }}<NewPip id="audit-log" /></p>
    <div class="bar">
      <label class="check"><input v-model="onlyFailed" type="checkbox" />{{ t('audit.only_failed') }}</label>
      <button v-busy="loading === 'refresh'" class="btn btn-small btn-ghost" type="button" @click="refresh"><Icon name="restart" :size="16" />{{ t('tk.refresh') }}</button>
    </div>
    <p v-if="error" class="error" role="alert">{{ error }}</p>
    <p v-else-if="loading && !entries.length" class="hint">{{ t('gen.loading') }}</p>
    <p v-else-if="!shown.length" class="hint">{{ t('audit.empty') }}</p>
    <ol v-else class="entries" data-testid="audit-entries">
      <li v-for="(e, i) in shown" :key="`${e.context_id}-${i}`" :class="{ failed: e.ok === false, system: e.kind === 'system' }">
        <span class="what">
          {{ describeActivity(e, nameOf) }}
          <span v-if="e.ok === false" class="badge" :title="e.error">{{ t('audit.failed') }}</span>
        </span>
        <span class="meta">
          <span>{{ changedBy(e) }}</span>
          <time :datetime="e.time" :title="new Date(e.time).toLocaleString()">{{ relativeTime(e.time) }}</time>
        </span>
        <span v-if="e.ok === false && e.error" class="why">{{ e.error }}</span>
      </li>
    </ol>
    <button v-if="more && !onlyFailed" v-busy="loading === 'older'" class="btn btn-small" type="button" @click="older">{{ t('audit.older') }}</button>
  </section>
</template>

<style scoped>
.audit {
  display: grid;
  gap: 12px;
}
.hint {
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.bar {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}
.check {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: var(--t-s);
}
.entries {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
  gap: 2px;
}
.entries li {
  display: grid;
  gap: 2px;
  padding: 8px 10px;
  border-radius: var(--radius-s, 8px);
  font-size: var(--t-s);
  min-width: 0;
}
.entries li:nth-child(odd) {
  background: var(--surface-2);
}
.entries li.failed {
  border-left: 3px solid var(--danger);
}
.what {
  overflow-wrap: anywhere;
}
.system .what {
  font-weight: var(--weight-label);
}
.meta {
  display: flex;
  flex-wrap: wrap;
  gap: 2px 12px;
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.badge {
  margin-inline-start: 6px;
  padding: 0 6px;
  border-radius: var(--radius-pill);
  font-size: var(--t-xs);
  background: var(--danger-soft);
  color: var(--danger);
}
.why,
.error {
  color: var(--danger);
  font-size: var(--t-xs);
  overflow-wrap: anywhere;
}
</style>
