<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { aroundLink, slotted, t, type Key } from '@/i18n'
import { markSeen } from '@/news'
import { choose, nothingNew, sendImport, sendImportFrom, summary, type ImportReport, type Picked, type RunningHa } from '@/settings/haImport'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'
import { vBusy } from '@/composables/busy'

const hass = useHass()
const toasts = useToasts()
const picker = ref<HTMLInputElement | null>(null)
const files = ref<Map<string, Picked> | null>(null)
const folder = ref('')
const preview = ref<ImportReport | null>(null)
const done = ref<ImportReport | null>(null)
const busy = ref<'reading' | 'applying' | null>(null)
const problem = ref<string | null>(null)
const showSkipped = ref(false)
// Or from a running Home Assistant: an address and token, or the bridge's.
const source = ref<RunningHa | null>(null)
const haUrl = ref('')
const haToken = ref('')
const bridgeUrl = ref('')

onMounted(async () => {
  // Offer the bridge's connection when it has one (an older server has no bridge: say nothing).
  try {
    const s = await hass.conn?.sendMessagePromise<{ url?: string }>({ type: 'runewatt/ha_bridge/status' })
    bridgeUrl.value = s?.url?.trim() ?? ''
  } catch {
    bridgeUrl.value = ''
  }
})

const report = computed(() => done.value ?? preview.value)
const lines = computed(() => (report.value ? summary(report.value) : []))
/** `summary` labels are English ids (tests and `data-count` use them); what to show for each. */
const LABEL: Record<string, Key> = {
  Floors: 'fl.title',
  Labels: 'lb.labels',
  Areas: 'settings.page.areas',
  Devices: 'pal.g_devices',
  Entities: 'nav.entities',
  Helpers: 'settings.page.helpers',
  Automations: 'nav.automations',
  Scripts: 'nav.scripts',
  Scenes: 'nav.scenes',
  'Energy settings': 'hi.energy',
}
const label = (id: string) => (LABEL[id] ? t(LABEL[id]) : id)
const intro = computed(() => slotted(t('hi.intro')))
const autoOff = computed(() => aroundLink(t('hi.auto_off')))
const why = (e: unknown) => (e instanceof Error ? e.message : String(e))

function pick() {
  if (busy.value) return
  problem.value = null
  picker.value?.click()
}

async function picked(e: Event) {
  const input = e.target as HTMLInputElement
  const list = [...(input.files ?? [])]
  input.value = ''
  if (!list.length || busy.value) return
  markSeen('ha-import')
  done.value = null
  preview.value = null
  showSkipped.value = false
  source.value = null
  folder.value = list[0]!.webkitRelativePath.split('/')[0] ?? ''
  const { send, tooBig } = choose(list.map((f) => ({ path: f.webkitRelativePath || f.name, size: f.size, text: () => f.text() })))
  if (tooBig.length) toasts.push(t('hi.too_big', { list: tooBig.join(', ') }), 'error')
  if (!send.size) {
    files.value = null
    problem.value = t('hi.not_ha', { folder: folder.value })
    return
  }
  files.value = send
  await run(false)
}

/** Read a running Home Assistant: the address and token given, or the bridge's. */
async function readRunning(from: RunningHa) {
  if (busy.value) return
  markSeen('ha-import-running')
  files.value = null
  done.value = null
  preview.value = null
  showSkipped.value = false
  source.value = from
  folder.value = from === 'bridge' ? bridgeUrl.value : from.url.trim()
  await run(false)
}

function fromForm() {
  if (busy.value) return
  problem.value = null
  if (!haUrl.value.trim() || !haToken.value.trim()) {
    problem.value = t('hi.need_token')
    return
  }
  void readRunning({ url: haUrl.value.trim(), token: haToken.value.trim() })
}

async function run(apply: boolean) {
  if (busy.value || (!files.value && !source.value)) return
  busy.value = apply ? 'applying' : 'reading'
  problem.value = null
  try {
    const s = await hass.freshHttpSession()
    if (!s) return
    const r = source.value ? await sendImportFrom(s, source.value, apply) : await sendImport(s, files.value!, apply)
    if (apply) {
      done.value = r
      preview.value = null
      toasts.push(t('hi.done_toast'), 'success')
    } else {
      preview.value = r
    }
  } catch (e) {
    problem.value = why(e)
    if (!apply) source.value = null
  } finally {
    busy.value = null
  }
}

function startOver() {
  files.value = null
  source.value = null
  haToken.value = ''
  preview.value = null
  done.value = null
  problem.value = null
}
</script>

<template>
  <section class="card" :aria-label="t('hi.title')" data-testid="ha-import">
    <h2>{{ t('hi.title') }} <NewPip id="ha-import" /></h2>
    <p class="hint">
      <template v-for="(part, i) in intro" :key="i"
        ><code v-if="part.slot === 'config'">configuration.yaml</code><code v-else-if="part.slot === 'secrets'">secrets.yaml</code
        ><template v-else>{{ part.text }}</template></template
      >
    </p>
    <p v-if="!hass.httpSession()" class="note">{{ t('hi.demo') }}</p>
    <template v-else>
      <input data-1p-ignore
        ref="picker"
        type="file"
        webkitdirectory
        multiple
        class="visually-hidden"
        tabindex="-1"
        aria-hidden="true"
        data-testid="ha-import-folder"
        @change="picked"
      />
      <div v-if="!report" class="actions">
        <button v-busy="busy === 'reading' && !source" type="button" class="btn btn-primary" :disabled="busy !== null && !!source" @click="pick">
          <Icon name="upload" :size="18" />{{ t('hi.choose') }}
        </button>
      </div>
      <form v-if="!report" class="running" :aria-label="t('hi.running_h')" data-testid="ha-import-running" @submit.prevent="fromForm">
        <h3>{{ t('hi.running_h') }} <NewPip id="ha-import-running" /></h3>
        <p class="hint">{{ t('hi.running_p') }}</p>
        <div class="fields">
          <label class="field">
            <span>{{ t('hi.address') }}</span>
            <input data-1p-ignore v-model="haUrl" class="input" type="url" inputmode="url" placeholder="http://homeassistant.local:8123" autocomplete="off" data-testid="ha-import-url" />
          </label>
          <label class="field">
            <span>{{ t('lg.token') }}</span>
            <input data-1p-ignore v-model="haToken" class="input" type="password" autocomplete="off" spellcheck="false" data-testid="ha-import-token" />
          </label>
        </div>
        <div class="actions">
          <button v-busy="busy === 'reading' && !!source && source !== 'bridge'" type="submit" class="btn" :disabled="busy !== null && (!source || source === 'bridge')" data-testid="ha-import-read">
            <Icon name="link" :size="18" />{{ t('hi.read') }}
          </button>
          <button
            v-if="bridgeUrl"
            type="button"
            v-busy="busy === 'reading' && source === 'bridge'"
            class="btn"
            :disabled="busy !== null && source !== 'bridge'"
            data-testid="ha-import-bridge"
            @click="readRunning('bridge')"
          >
            {{ t('hi.use_bridge', { url: bridgeUrl }) }}
          </button>
        </div>
      </form>
      <p v-if="problem" class="status bad" role="alert"><Icon name="alert" :size="18" /><span>{{ problem }}</span></p>

      <template v-if="report">
        <p class="status" role="status" data-testid="ha-import-status">
          <Icon :name="done ? 'check' : 'eye'" :size="18" />
          <span v-if="done">{{ t('hi.brought', { folder }) }}</span>
          <span v-else-if="nothingNew(report)">{{ t('hi.all_here', { folder }) }}</span>
          <span v-else>{{ t('hi.would', { folder }) }}</span>
        </p>
        <dl class="counts">
          <template v-for="l in lines" :key="l.label">
            <dt>{{ label(l.label) }}</dt>
            <dd :data-count="l.label">
              {{ l.n }}<span v-if="l.of !== l.n" class="of">{{ t('hi.of', { n: l.of }) }}</span>
            </dd>
          </template>
        </dl>
        <p v-if="report.automations.length" class="hint">
          {{ autoOff[0] }}<RouterLink to="/automations">{{ t('nav.automations') }}</RouterLink>{{ autoOff[1] }}
          <template v-if="report.automation_drafts.length">{{ t('hi.drafts', { count: report.automation_drafts.length }) }}</template>
        </p>
        <p v-if="report.entities.length" class="hint">{{ t('hi.unavailable') }}</p>
        <div v-if="report.skipped.length" class="skipped">
          <button type="button" class="btn btn-small" :aria-expanded="showSkipped" @click="showSkipped = !showSkipped">
            <Icon :name="showSkipped ? 'up' : 'down'" :size="16" />{{ t('hi.left_out', { count: report.skipped.length }) }}
          </button>
          <ul v-if="showSkipped" data-testid="ha-import-skipped">
            <li v-for="(s, i) in report.skipped" :key="i">
              <span class="what">{{ s.what }}</span> <span class="why">({{ s.kind }}): {{ s.why }}</span>
            </li>
          </ul>
        </div>
        <div class="actions">
          <button
            v-if="!done && !nothingNew(report)"
            type="button"
            v-busy="busy === 'applying'"
            class="btn btn-primary"
            data-testid="ha-import-apply"
            @click="run(true)"
          >
            <Icon name="download" :size="18" />{{ t('hi.apply') }}
          </button>
          <button type="button" class="btn" :disabled="busy !== null" @click="startOver">
            {{ done ? t('gen.done') : t('gen.cancel') }}
          </button>
        </div>
      </template>
    </template>
  </section>
</template>

<style scoped>
.card {
  display: grid;
  gap: 12px;
  padding: 20px 24px;
  border-radius: var(--radius-l);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  border: var(--outline);
  box-shadow: var(--elev-1);
}
.card h2 {
  font-size: var(--t-l);
  display: flex;
  align-items: center;
  gap: 8px;
}
.note,
.hint {
  color: var(--ink-muted);
  margin: 0;
}
.hint {
  font-size: var(--t-s);
}
.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
}
.status {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  margin: 0;
}
.status.bad {
  color: var(--danger);
  font-weight: var(--weight-strong);
}
.running {
  display: grid;
  gap: 10px;
  padding-top: 12px;
  border-top: var(--outline);
}
.running h3 {
  font-size: var(--t-m);
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
}
.fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
  gap: 12px;
}
.field {
  display: grid;
  gap: 4px;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.counts {
  display: grid;
  grid-template-columns: max-content max-content;
  gap: 4px 24px;
  margin: 0;
}
.counts dt {
  color: var(--ink-muted);
}
.counts dd {
  margin: 0;
  font-weight: var(--weight-strong);
  font-variant-numeric: tabular-nums;
}
.of {
  font-weight: 400;
  color: var(--ink-muted);
}
.skipped ul {
  margin: 8px 0 0;
  padding-left: 20px;
  display: grid;
  gap: 4px;
  font-size: var(--t-s);
  max-height: 320px;
  overflow: auto;
}
.why {
  color: var(--ink-muted);
}
</style>
