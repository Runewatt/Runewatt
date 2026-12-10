<script setup lang="ts">
import IconPicker from '@/components/IconPicker.vue'
import { computed, onMounted, reactive, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { stateLabel } from '@/utils/entity'
import { locale, slotted, t as tr } from '@/i18n'
import { vRoving } from '@/composables/roving'
import {
  GROUP_AGGREGATES,
  GROUP_TYPES,
  HELPER_DOMAINS,
  HELPER_LABELS,
  WEEK,
  dayText,
  helperEntityId,
  helperFields,
  weekdayName,
  type HelperDomain,
  type HelperItem,
  type ScheduleBlock,
} from '@/ha/registry'

const hass = useHass()
const ui = useUi()
const toasts = useToasts()

const lists = ref<Partial<Record<HelperDomain, HelperItem[]>>>({})
const unsupported = ref(false)

async function load() {
  const c = hass.conn
  if (!c) return
  try {
    // A server older than a kind (schedules came in v0.3.64, template sensors in v0.3.65, groups
    // in v0.3.67) has none of it.
    const late: string[] = ['schedule', 'template', 'group']
    const all = await Promise.all(
      HELPER_DOMAINS.map((d) => c.sendMessagePromise<HelperItem[]>({ type: `${d}/list` }).catch((e: unknown) => (late.includes(d) ? [] : Promise.reject(e)))),
    )
    lists.value = Object.fromEntries(HELPER_DOMAINS.map((d, i) => [d, all[i]]))
    unsupported.value = false
  } catch {
    unsupported.value = true
  }
}
onMounted(() => void load())
// Helpers made or deleted elsewhere change the registry: follow along.
watch(() => hass.registry, () => void load())

const kind = ref<HelperDomain>('input_boolean')
const fields = reactive<Record<string, string>>({})
const problem = ref('')
const creating = ref(false)
watch(kind, (k) => {
  for (const f of Object.keys(fields)) if (f !== 'name' && f !== 'icon') delete fields[f]
  if (k === 'template') fields.template_type = 'sensor'
  if (k === 'group') Object.assign(fields, { group_type: 'light', aggregate: 'mean' })
  problem.value = ''
})

async function create() {
  const f = helperFields(kind.value, fields)
  if (typeof f === 'string') {
    problem.value = f
    return
  }
  problem.value = ''
  creating.value = true
  try {
    await hass.edit({ type: `${kind.value}/create`, ...f })
    toasts.push(tr('hp.made_x', { name: String(f.name) }), 'success')
    for (const k of Object.keys(fields)) delete fields[k]
    await load()
  } catch {
    /* toasted */
  } finally {
    creating.value = false
  }
}

/** The entities a group of the form's type can hold, by name. */
const candidates = computed(() => {
  const t = fields.group_type ?? 'light'
  return Object.values(hass.entities)
    .filter((e) => e.entity_id.startsWith(`${t}.`))
    .map((e) => ({ id: e.entity_id, name: String(e.attributes.friendly_name ?? e.entity_id) }))
    .sort((a, b) => a.name.localeCompare(b.name))
})
const picked = computed(() => new Set((fields.entities ?? '').split('\n').filter(Boolean)))
function pick(id: string, on: boolean) {
  const s = new Set(picked.value)
  if (on) s.add(id)
  else s.delete(id)
  fields.entities = [...s].join('\n')
}
watch(
  () => fields.group_type,
  () => {
    fields.entities = ''
  },
)

/** Copy Monday's times to Tuesday through Friday. */
function sameAsMonday() {
  for (const [day] of WEEK.slice(1, 5)) fields[day] = fields.monday ?? ''
}

/** A schedule's week in a line: `Mon 07:00-09:00 · Sat 10:00-12:00`. */
function weekLine(item: HelperItem): string {
  return WEEK.map(([d]) => [weekdayName(d, 'short'), dayText(item[d] as ScheduleBlock[] | undefined)])
    .filter(([, t]) => t)
    .map(([l, t]) => `${l} ${t}`)
    .join(' · ')
}

async function remove(domain: HelperDomain, item: HelperItem) {
  if (!confirm(tr('hp.confirm_delete', { name: item.name }))) return
  try {
    await hass.edit({ type: `${domain}/delete`, [`${domain}_id`]: item.id })
    await load()
  } catch {
    /* toasted */
  }
}

const groups = computed(() =>
  HELPER_DOMAINS.map((d) => ({
    domain: d,
    label: HELPER_LABELS[d].label,
    items: (lists.value[d] ?? []).map((item) => {
      const eid = helperEntityId(d, item, hass.registry)
      const e = hass.entities[eid]
      return { item, eid, state: e ? stateLabel(e) : tr('hp.disabled') }
    }),
  })).filter((g) => g.items.length),
)

// English runs the kind into the button's sentence; other languages put it after a colon, as named.
const makeLabel = computed(() => tr('hp.make_x', { kind: locale.value.startsWith('en') ? HELPER_LABELS[kind.value].label.toLowerCase() : HELPER_LABELS[kind.value].label }))
// The options' example, one per line: translations list them with commas.
const optionsExample = computed(() => tr('hp.ph_options').split(/\s*[,、，]\s*/).join('\n'))
</script>

<template>
  <div class="helpers">
    <p v-if="unsupported" class="note">{{ tr('hp.unsupported') }}</p>
    <template v-else>
      <section v-for="g in groups" :key="g.domain" class="card" :aria-label="g.label">
        <h2>{{ g.label }}</h2>
        <ul class="list">
          <li v-for="h in g.items" :key="h.item.id" :data-helper="h.eid">
            <button type="button" class="open" @click="ui.openEntity(h.eid)">
              <span class="name">{{ hass.entities[h.eid]?.attributes.friendly_name ?? h.item.name }}</span>
              <code class="eid">{{ h.eid }}</code>
              <span v-if="g.domain === 'schedule'" class="week">{{ weekLine(h.item) }}</span>
            </button>
            <span class="state">{{ h.state }}</span>
            <button type="button" class="icon-btn" :aria-label="tr('hp.delete_x', { name: h.item.name })" @click="remove(g.domain, h.item)"><Icon name="trash" :size="18" /></button>
          </li>
        </ul>
      </section>
      <p v-if="!groups.length" class="note">{{ tr('hp.none') }}</p>
      <section class="card" :aria-label="tr('hp.make')">
        <h2>{{ tr('hp.make') }}<NewPip id="timers" /></h2>
        <p class="hint">{{ tr('hp.intro') }}</p>
        <div class="kinds" role="radiogroup" v-roving :aria-label="tr('hp.kind')">
          <button
            v-for="d in HELPER_DOMAINS"
            :key="d"
            type="button"
            role="radio"
            class="kind"
            :aria-checked="kind === d"
            :data-kind="d"
            @click="kind = d"
          >
            <strong>{{ HELPER_LABELS[d].label }}<NewPip v-if="d === 'schedule'" id="schedules" /><NewPip v-if="d === 'template'" id="template-sensors" /><NewPip v-if="d === 'group'" id="groups" /></strong>
            <span>{{ HELPER_LABELS[d].blurb }}</span>
          </button>
        </div>
        <p class="blurb" aria-hidden="true">{{ HELPER_LABELS[kind].blurb }}</p>
        <form class="form" @submit.prevent="create">
          <label class="field wide">
            <span>{{ tr('nd.name') }}</span>
            <input v-model="fields.name" class="input" maxlength="255" :placeholder="tr('hp.ph_name')" data-testid="helper-name" />
          </label>
          <label class="field">
            <span>{{ tr('hp.icon') }}</span>
            <IconPicker v-model="fields.icon" />
          </label>
          <template v-if="kind === 'input_number'">
            <label class="field"><span>{{ tr('hp.f_min') }}</span><input v-model="fields.min" class="input" inputmode="decimal" placeholder="0" /></label>
            <label class="field"><span>{{ tr('hp.f_max') }}</span><input v-model="fields.max" class="input" inputmode="decimal" placeholder="100" /></label>
            <label class="field"><span>{{ tr('hp.f_step') }}</span><input v-model="fields.step" class="input" inputmode="decimal" placeholder="1" /></label>
            <label class="field"><span>{{ tr('hp.f_unit') }}</span><input v-model="fields.unit_of_measurement" class="input" placeholder="°C" /></label>
          </template>
          <label v-else-if="kind === 'input_select'" class="field wide">
            <span>{{ tr('hp.f_options') }}</span>
            <textarea v-model="fields.options" class="input options" :placeholder="optionsExample" data-testid="helper-options"></textarea>
          </label>
          <template v-else-if="kind === 'input_text'">
            <label class="field"><span>{{ tr('hp.f_shortest') }}</span><input v-model="fields.min" class="input" inputmode="numeric" placeholder="0" /></label>
            <label class="field"><span>{{ tr('hp.f_longest') }}</span><input v-model="fields.max" class="input" inputmode="numeric" placeholder="100" /></label>
            <label class="field wide"><span>{{ tr('hp.f_pattern') }}</span><input v-model="fields.pattern" class="input" spellcheck="false" /></label>
          </template>
          <label v-else-if="kind === 'input_datetime'" class="field">
            <span>{{ tr('hp.f_holds') }}</span>
            <select v-model="fields.has" class="input" data-testid="helper-has">
              <option value="both">{{ tr('hp.o_both') }}</option>
              <option value="date">{{ tr('hp.o_date') }}</option>
              <option value="time">{{ tr('hp.o_time') }}</option>
            </select>
          </label>
          <template v-else-if="kind === 'timer'">
            <label class="field"><span>{{ tr('hp.f_runs') }}</span><input v-model="fields.duration" class="input" placeholder="0:05:00" data-testid="helper-duration" /></label>
            <label class="check wide">
              <input type="checkbox" :checked="fields.restore === 'true'" @change="fields.restore = ($event.target as HTMLInputElement).checked ? 'true' : ''" />
              {{ tr('hp.restore') }}
            </label>
          </template>
          <template v-else-if="kind === 'template'">
            <label class="field">
              <span>{{ tr('hp.f_gives') }}</span>
              <select v-model="fields.template_type" class="input" data-testid="helper-template-type">
                <option value="sensor">{{ tr('hp.o_value') }}</option>
                <option value="binary_sensor">{{ tr('hp.o_onoff') }}</option>
              </select>
            </label>
            <label v-if="fields.template_type !== 'binary_sensor'" class="field">
              <span>{{ tr('hp.f_unit') }}</span><input v-model="fields.unit_of_measurement" class="input" placeholder="°C" />
            </label>
            <label class="field wide">
              <span>{{ tr('hp.f_template') }}</span>
              <textarea
                v-model="fields.state"
                class="input options code"
                spellcheck="false"
                :placeholder="fields.template_type === 'binary_sensor' ? `{{ is_state('binary_sensor.front_door', 'on') }}` : `{{ states('sensor.outside') | float(0) + 1 }}`"
                data-testid="helper-template"
              ></textarea>
            </label>
            <p class="hint wide">
              <template v-for="(part, i) in slotted(tr('hp.tpl_hint'))" :key="i"
                ><code v-if="part.slot">now()</code><template v-else>{{ part.text }}</template></template
              >
            </p>
          </template>
          <template v-else-if="kind === 'group'">
            <label class="field">
              <span>{{ tr('hp.f_of') }}</span>
              <select v-model="fields.group_type" class="input" data-testid="helper-group-type">
                <option v-for="[g, label] in GROUP_TYPES" :key="g" :value="g">{{ tr(label) }}</option>
              </select>
            </label>
            <template v-if="fields.group_type === 'sensor'">
              <label class="field">
                <span>{{ tr('hp.f_shows') }}</span>
                <select v-model="fields.aggregate" class="input" data-testid="helper-group-aggregate">
                  <option v-for="[a, label] in GROUP_AGGREGATES" :key="a" :value="a">{{ tr(label) }}</option>
                </select>
              </label>
              <label class="field"><span>{{ tr('hp.f_unit') }}</span><input v-model="fields.unit_of_measurement" class="input" :placeholder="tr('hp.ph_unit')" /></label>
              <label class="check wide">
                <input
                  type="checkbox"
                  :checked="fields.ignore_non_numeric === 'true'"
                  @change="fields.ignore_non_numeric = ($event.target as HTMLInputElement).checked ? 'true' : ''"
                />
                {{ tr('hp.ignore') }}
              </label>
            </template>
            <label v-else class="check wide">
              <input type="checkbox" :checked="fields.all === 'true'" @change="fields.all = ($event.target as HTMLInputElement).checked ? 'true' : ''" />
              {{ tr('hp.all') }}
            </label>
            <fieldset class="field wide members" data-testid="helper-group-members">
              <legend>{{ tr('hp.members') }}</legend>
              <p v-if="!candidates.length" class="hint">{{ tr('hp.nothing_kind') }}</p>
              <label v-for="c in candidates" :key="c.id" class="check">
                <input type="checkbox" :checked="picked.has(c.id)" @change="pick(c.id, ($event.target as HTMLInputElement).checked)" />
                {{ c.name }} <code class="eid">{{ c.id }}</code>
              </label>
            </fieldset>
          </template>
          <template v-else-if="kind === 'schedule'">
            <p class="hint wide">
              <template v-for="(part, i) in slotted(tr('hp.sched_hint'))" :key="i"
                ><code v-if="part.slot === 'example'">7:00-9:00, 17:00-22:30</code><code v-else-if="part.slot">24:00</code
                ><template v-else>{{ part.text }}</template></template
              >
            </p>
            <label v-for="[day] in WEEK" :key="day" class="field">
              <span>{{ weekdayName(day) }}</span>
              <input v-model="fields[day]" class="input" placeholder="7:00-9:00" spellcheck="false" :data-testid="`helper-${day}`" />
            </label>
            <div class="wide">
              <button type="button" class="btn btn-small" :disabled="!fields.monday" @click="sameAsMonday">{{ tr('hp.same_monday') }}</button>
            </div>
          </template>
          <template v-else-if="kind === 'counter'">
            <label class="field"><span>{{ tr('hp.f_start') }}</span><input v-model="fields.initial" class="input" inputmode="numeric" placeholder="0" /></label>
            <label class="field"><span>{{ tr('hp.f_step') }}</span><input v-model="fields.step" class="input" inputmode="numeric" placeholder="1" /></label>
            <label class="field"><span>{{ tr('hp.f_min') }}</span><input v-model="fields.minimum" class="input" inputmode="numeric" :placeholder="tr('hp.ph_none')" /></label>
            <label class="field"><span>{{ tr('hp.f_max') }}</span><input v-model="fields.maximum" class="input" inputmode="numeric" :placeholder="tr('hp.ph_none')" /></label>
          </template>
          <p v-if="problem" class="err wide" role="alert">{{ problem }}</p>
          <div class="wide">
            <button type="submit" class="btn btn-primary" :disabled="creating" data-testid="helper-create">
              <Icon name="plus" :size="18" />{{ makeLabel }}
            </button>
          </div>
        </form>
      </section>

    </template>
  </div>
</template>

<style scoped>
.helpers {
  display: grid;
  gap: 20px;
}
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
}
.note,
.hint {
  margin: 0;
  color: var(--ink-muted);
}
.hint {
  font-size: var(--t-s);
}
.kinds {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
  gap: 8px;
}
.kind {
  display: grid;
  align-content: start;
  gap: 2px;
  text-align: left;
  padding: 10px 12px;
  border-radius: var(--radius-m);
  background: var(--surface-2);
  border: 1.5px solid transparent;
  font-size: var(--t-s);
}
.kind span {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.kind[aria-checked='true'] {
  border-color: var(--selection);
}
/* On a phone the kinds are a grid of names, with the chosen one's example under it. */
.blurb {
  display: none;
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
@media (max-width: 520px) {
  .kinds {
    grid-template-columns: 1fr 1fr;
  }
  .kind span {
    display: none;
  }
  .blurb {
    display: block;
  }
}
.form {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
  gap: 12px;
}
.wide {
  grid-column: 1 / -1;
}
.options {
  min-height: 100px;
  font-family: inherit;
}
.members {
  display: grid;
  gap: 6px;
  max-height: 240px;
  overflow: auto;
  border: var(--outline);
  border-radius: var(--radius-m);
  padding: 8px 12px;
  margin: 0;
}
.members legend {
  padding: 0 4px;
}
.options.code {
  font-family: ui-monospace, 'SF Mono', Menlo, monospace;
  font-size: var(--t-s);
}
.check {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}
.err {
  margin: 0;
  color: var(--danger);
  font-weight: 700;
  font-size: var(--t-s);
}
.list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: grid;
}
.list li {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 0;
  border-top: var(--outline);
}
.open {
  flex: 1;
  min-width: 0;
  display: grid;
  text-align: left;
  padding: 6px 0;
}
.name {
  font-weight: 700;
}
.eid {
  color: var(--ink-muted);
  font-size: var(--t-xs);
  overflow: hidden;
  text-overflow: ellipsis;
}
.week {
  color: var(--ink-muted);
  font-size: var(--t-xs);
}
.state {
  color: var(--ink-muted);
  font-size: var(--t-s);
  font-variant-numeric: tabular-nums;
}
</style>
