<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { choose, nothingNew, sendImport, sendImportFrom, summary, type ImportReport, type Picked, type RunningHa } from '@/settings/haImport'
import { useHass } from '@/stores/hass'
import { useToasts } from '@/stores/toasts'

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
const why = (e: unknown) => (e instanceof Error ? e.message : String(e))

function pick() {
  problem.value = null
  picker.value?.click()
}

async function picked(e: Event) {
  const input = e.target as HTMLInputElement
  const list = [...(input.files ?? [])]
  input.value = ''
  if (!list.length) return
  markSeen('ha-import')
  done.value = null
  preview.value = null
  showSkipped.value = false
  source.value = null
  folder.value = list[0]!.webkitRelativePath.split('/')[0] ?? ''
  const { send, tooBig } = choose(list.map((f) => ({ path: f.webkitRelativePath || f.name, size: f.size, text: () => f.text() })))
  if (tooBig.length) toasts.push(`Left out, too big: ${tooBig.join(', ')}`, 'error')
  if (!send.size) {
    files.value = null
    problem.value = `“${folder.value}” doesn't look like Home Assistant's config folder: it has no .storage folder or automations.yaml. Choose the folder with configuration.yaml in it.`
    return
  }
  files.value = send
  await run(false)
}

/** Read a running Home Assistant: the address and token given, or the bridge's. */
async function readRunning(from: RunningHa) {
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
  problem.value = null
  if (!haUrl.value.trim() || !haToken.value.trim()) {
    problem.value = 'Give Home Assistant’s address and a long-lived access token (your profile › Security in Home Assistant).'
    return
  }
  void readRunning({ url: haUrl.value.trim(), token: haToken.value.trim() })
}

async function run(apply: boolean) {
  const s = await hass.freshHttpSession()
  if (!s || (!files.value && !source.value)) return
  busy.value = apply ? 'applying' : 'reading'
  problem.value = null
  try {
    const r = source.value ? await sendImportFrom(s, source.value, apply) : await sendImport(s, files.value!, apply)
    if (apply) {
      done.value = r
      preview.value = null
      toasts.push('Home Assistant setup brought over', 'success')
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
  <section class="card" aria-label="Bring over a Home Assistant setup" data-testid="ha-import">
    <h2>Bring over a Home Assistant setup <NewPip id="ha-import" /></h2>
    <p class="hint">
      Copies your areas, devices, entities, helpers, automations, scripts and scenes from Home Assistant, so you don't set them up
      again. Choose Home Assistant's config folder (the one with <code>configuration.yaml</code>); only the few files the import reads
      are sent to Runewatt, never its database, logs or <code>secrets.yaml</code>. Or read them from Home Assistant while it runs.
      You see what would come before anything changes.
    </p>
    <p v-if="!hass.httpSession()" class="note">Importing needs a Runewatt server; it isn't part of the demo.</p>
    <template v-else>
      <input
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
        <button type="button" class="btn btn-primary" :disabled="busy !== null" @click="pick">
          <Icon name="upload" :size="18" />{{ busy === 'reading' && !source ? 'Reading…' : 'Choose the folder' }}
        </button>
      </div>
      <form v-if="!report" class="running" aria-label="From a running Home Assistant" data-testid="ha-import-running" @submit.prevent="fromForm">
        <h3>Or from a running Home Assistant <NewPip id="ha-import-running" /></h3>
        <p class="hint">
          Runewatt asks it for everything over its own connection, YAML packages included. Needs an administrator's long-lived access
          token, made in Home Assistant under your profile › Security. The token is used once and not kept.
        </p>
        <div class="fields">
          <label class="field">
            <span>Address</span>
            <input v-model="haUrl" class="input" type="url" inputmode="url" placeholder="http://homeassistant.local:8123" autocomplete="off" data-testid="ha-import-url" />
          </label>
          <label class="field">
            <span>Access token</span>
            <input v-model="haToken" class="input" type="password" autocomplete="off" spellcheck="false" data-testid="ha-import-token" />
          </label>
        </div>
        <div class="actions">
          <button type="submit" class="btn" :disabled="busy !== null" data-testid="ha-import-read">
            <Icon name="link" :size="18" />{{ busy === 'reading' && source && source !== 'bridge' ? 'Asking Home Assistant…' : 'Read it' }}
          </button>
          <button
            v-if="bridgeUrl"
            type="button"
            class="btn"
            :disabled="busy !== null"
            data-testid="ha-import-bridge"
            @click="readRunning('bridge')"
          >
            {{ busy === 'reading' && source === 'bridge' ? 'Asking Home Assistant…' : `Use the bridge's (${bridgeUrl})` }}
          </button>
        </div>
      </form>
      <p v-if="problem" class="status bad" role="alert"><Icon name="alert" :size="18" /><span>{{ problem }}</span></p>

      <template v-if="report">
        <p class="status" role="status" data-testid="ha-import-status">
          <Icon :name="done ? 'check' : 'eye'" :size="18" />
          <span v-if="done">Brought over from “{{ folder }}”.</span>
          <span v-else-if="nothingNew(report)">Everything in “{{ folder }}” is here already.</span>
          <span v-else>From “{{ folder }}”, this would come over. Nothing has changed yet.</span>
        </p>
        <dl class="counts">
          <template v-for="l in lines" :key="l.label">
            <dt>{{ l.label }}</dt>
            <dd :data-count="l.label">
              {{ l.n }}<span v-if="l.of !== l.n" class="of"> of {{ l.of }}</span>
            </dd>
          </template>
        </dl>
        <p v-if="report.automations.length" class="hint">
          Automations come over turned off, so nothing happens twice while Home Assistant still runs. Turn each on in
          <RouterLink to="/automations">Automations</RouterLink> once you've looked it over.
          <template v-if="report.automation_drafts.length">
            {{ report.automation_drafts.length }} need changes first, and come over as drafts.
          </template>
        </p>
        <p v-if="report.entities.length" class="hint">
          Entities show as unavailable until a plugin or the Home Assistant bridge provides them.
        </p>
        <div v-if="report.skipped.length" class="skipped">
          <button type="button" class="btn btn-small" :aria-expanded="showSkipped" @click="showSkipped = !showSkipped">
            <Icon :name="showSkipped ? 'up' : 'down'" :size="16" />{{ report.skipped.length }} left out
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
            class="btn btn-primary"
            :disabled="busy !== null"
            data-testid="ha-import-apply"
            @click="run(true)"
          >
            <Icon name="download" :size="18" />{{ busy === 'applying' ? 'Bringing it over…' : 'Bring it over' }}
          </button>
          <button type="button" class="btn" :disabled="busy !== null" @click="startOver">
            {{ done ? 'Done' : 'Cancel' }}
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
  font-weight: 700;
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
  font-weight: 700;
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
