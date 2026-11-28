<script setup lang="ts">
import { computed, ref } from 'vue'
import { RouterLink } from 'vue-router'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { choose, nothingNew, sendImport, summary, type ImportReport, type Picked } from '@/settings/haImport'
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

async function run(apply: boolean) {
  const s = await hass.freshHttpSession()
  if (!s || !files.value) return
  busy.value = apply ? 'applying' : 'reading'
  problem.value = null
  try {
    const r = await sendImport(s, files.value, apply)
    if (apply) {
      done.value = r
      preview.value = null
      toasts.push('Home Assistant setup brought over', 'success')
    } else {
      preview.value = r
    }
  } catch (e) {
    problem.value = why(e)
  } finally {
    busy.value = null
  }
}

function startOver() {
  files.value = null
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
      are sent to Runewatt, never its database, logs or <code>secrets.yaml</code>. You see what would come before anything changes.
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
          <Icon name="upload" :size="18" />{{ busy === 'reading' ? 'Reading…' : 'Choose the folder' }}
        </button>
      </div>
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
