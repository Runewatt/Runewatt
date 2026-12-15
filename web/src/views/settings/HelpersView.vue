<script setup lang="ts">
import IconPicker from '@/components/IconPicker.vue'
import { computed, nextTick, onMounted, reactive, ref, watch } from 'vue'
import Icon from '@/components/Icon.vue'
import NewPip from '@/components/NewPip.vue'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useToasts } from '@/stores/toasts'
import { stateLabel } from '@/utils/entity'
import { markSeen } from '@/news'
import { locale, slotted, t as tr } from '@/i18n'
import { vRoving } from '@/composables/roving'
import { useBusy, vBusy } from '@/composables/busy'
import {
  ALARM_CODE,
  ALARM_MODES,
  GROUP_AGGREGATES,
  GROUP_TYPES,
  HELPER_DOMAINS,
  HELPER_LABELS,
  WEEK,
  dayText,
  helperEntityId,
  helperFields,
  helperForm,
  helperPatch,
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
    // in v0.3.67, alarms later) has none of it.
    const late: string[] = ['schedule', 'template', 'group', 'alarm']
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
/** The helper the form is changing, or null while it makes a new one. */
const editing = ref<{ domain: HelperDomain; item: HelperItem } | null>(null)
const formCard = ref<HTMLElement | null>(null)
watch(kind, (k) => {
  // Opening a helper to change it sets the kind and its settings together.
  if (editing.value) return
  for (const f of Object.keys(fields)) if (f !== 'name' && f !== 'icon') delete fields[f]
  if (k === 'template') fields.template_type = 'sensor'
  if (k === 'group') Object.assign(fields, { group_type: 'light', aggregate: 'mean' })
  if (k === 'alarm') Object.assign(fields, { away_on: 'true', home_on: 'true' })
  problem.value = ''
})

const busy = useBusy()

async function create() {
  if (creating.value) return
  const was = editing.value
  const f = was ? helperPatch(was.domain, was.item, fields) : helperFields(kind.value, fields)
  if (typeof f === 'string') {
    problem.value = f
    return
  }
  problem.value = ''
  creating.value = true
  try {
    if (was) {
      await hass.edit({ type: `${was.domain}/update`, [`${was.domain}_id`]: was.item.id, ...f })
      toasts.push(tr('hp.saved_x', { name: String(f.name) }), 'success')
      markSeen('edit-helpers')
      editing.value = null
    } else {
      await hass.edit({ type: `${kind.value}/create`, ...f })
      toasts.push(tr('hp.made_x', { name: String(f.name) }), 'success')
      if (kind.value === 'alarm') markSeen('alarm-helper')
    }
    for (const k of Object.keys(fields)) delete fields[k]
    // The save is done: the form is free again before the list reloads (a registry change may
    // already have shown the new helper, and a press meanwhile must not be dropped).
    creating.value = false
    await load()
  } catch {
    /* toasted */
  } finally {
    creating.value = false
  }
}

/** Open a helper in the form to change its name, icon and settings. Its entity id stays. */
function edit(domain: HelperDomain, item: HelperItem) {
  editing.value = { domain, item }
  kind.value = domain
  for (const k of Object.keys(fields)) delete fields[k]
  Object.assign(fields, helperForm(domain, item))
  problem.value = ''
  formCard.value?.scrollIntoView?.({ behavior: 'smooth', block: 'start' })
  void nextTick(() => formCard.value?.querySelector<HTMLInputElement>('[data-testid="helper-name"]')?.focus({ preventScroll: true }))
}

function stopEditing() {
  editing.value = null
  for (const k of Object.keys(fields)) delete fields[k]
  problem.value = ''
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
    if (!editing.value) fields.entities = ''
  },
)

/** What an alarm's modes can watch: on-off sensors, and any other entity one already watches. */
const sensorCandidates = computed(() => {
  const ids = new Set(Object.keys(hass.entities).filter((id) => id.startsWith('binary_sensor.')))
  for (const [m] of ALARM_MODES) for (const id of (fields[`${m}_sensors`] ?? '').split('\n')) if (id) ids.add(id)
  return [...ids]
    .map((id) => ({ id, name: String(hass.entities[id]?.attributes.friendly_name ?? id) }))
    .sort((a, b) => a.name.localeCompare(b.name))
})
const watches = (mode: string, id: string) => (fields[`${mode}_sensors`] ?? '').split('\n').includes(id)
function watchSensor(mode: string, id: string, on: boolean) {
  const s = new Set((fields[`${mode}_sensors`] ?? '').split('\n').filter(Boolean))
  if (on) s.add(id)
  else s.delete(id)
  fields[`${mode}_sensors`] = [...s].join('\n')
}
/** A checkbox's text field: `value` when checked, `''` (the default) when not. */
const checkbox = (k: string, value: string) => (ev: Event) => (fields[k] = (ev.target as HTMLInputElement).checked === (value === 'true') ? value : '')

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
    if (editing.value?.item.id === item.id && editing.value.domain === domain) stopEditing()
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
/** The options as typed so far, for picking which one a dropdown starts on. */
const optionList = computed(() => [...new Set((fields.options ?? '').split('\n').map((o) => o.trim()).filter(Boolean))])
const makeLabel = computed(() => tr('hp.make_x', { kind: locale.value.startsWith('en') ? HELPER_LABELS[kind.value].label.toLowerCase() : HELPER_LABELS[kind.value].label }))
// The options' example, one per line: translations list them with commas.
const optionsExample = computed(() => tr('hp.ph_options').split(/\s*[,、，]\s*/).join('\n'))
</script>

<template>
  <div class="helpers">
    <p v-if="unsupported" class="note">{{ tr('hp.unsupported') }}</p>
    <template v-else>
      <section v-for="(g, gi) in groups" :key="g.domain" class="card" :aria-label="g.label">
        <h2>{{ g.label }}<NewPip v-if="gi === 0" id="edit-helpers" /></h2>
        <ul class="list">
          <li v-for="h in g.items" :key="h.item.id" :data-helper="h.eid">
            <button type="button" class="open" @click="ui.openEntity(h.eid)">
              <span class="name">{{ hass.entities[h.eid]?.attributes.friendly_name ?? h.item.name }}</span>
              <code class="eid">{{ h.eid }}</code>
              <span v-if="g.domain === 'schedule'" class="week">{{ weekLine(h.item) }}</span>
            </button>
            <span class="state">{{ h.state }}</span>
            <button type="button" class="icon-btn" :aria-label="tr('hp.edit_x', { name: h.item.name })" :aria-pressed="editing?.domain === g.domain && editing.item.id === h.item.id" data-testid="helper-edit" @click="edit(g.domain, h.item)"><Icon name="edit" :size="18" /></button>
            <button v-busy="busy.is(`delete:${h.item.id}`)" type="button" class="icon-btn" :aria-label="tr('hp.delete_x', { name: h.item.name })" data-testid="helper-delete" @click="busy.run(`delete:${h.item.id}`, () => remove(g.domain, h.item))"><Icon name="trash" :size="18" /></button>
          </li>
        </ul>
      </section>
      <p v-if="!groups.length" class="note">{{ tr('hp.none') }}</p>
      <section ref="formCard" class="card" :aria-label="editing ? tr('hp.change_x', { name: editing.item.name }) : tr('hp.make')" data-testid="helper-form">
        <template v-if="editing">
          <h2>{{ tr('hp.change_x', { name: editing.item.name }) }}</h2>
          <p class="hint">{{ tr('hp.edit_intro', { kind: HELPER_LABELS[editing.domain].label }) }}</p>
        </template>
        <template v-else>
          <h2>{{ tr('hp.make') }}<NewPip id="timers" /></h2>
          <p class="hint">{{ tr('hp.intro') }}</p>
        </template>
        <div v-if="!editing" class="kinds" role="radiogroup" v-roving :aria-label="tr('hp.kind')">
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
            <strong>{{ HELPER_LABELS[d].label }}<NewPip v-if="d === 'schedule'" id="schedules" /><NewPip v-if="d === 'template'" id="template-sensors" /><NewPip v-if="d === 'group'" id="groups" /><NewPip v-if="d === 'alarm'" id="alarm-helper" /><NewPip v-if="d === 'todo'" id="shared-lists" /></strong>
            <span>{{ HELPER_LABELS[d].blurb }}</span>
          </button>
        </div>
        <p v-if="!editing" class="blurb" aria-hidden="true">{{ HELPER_LABELS[kind].blurb }}</p>
        <form class="form" @submit.prevent="create">
          <label class="field wide">
            <span>{{ tr('nd.name') }}</span>
            <input v-model="fields.name" class="input" maxlength="255" :placeholder="tr('hp.ph_name')" data-testid="helper-name" />
          </label>
          <label class="field">
            <span>{{ tr('hp.icon') }}</span>
            <IconPicker v-model="fields.icon" />
          </label>
          <label v-if="kind === 'input_boolean'" class="field">
            <span>{{ tr('hp.f_starts') }}</span>
            <select v-model="fields.initial" class="input" data-testid="helper-initial">
              <option :value="undefined">{{ tr('hp.o_last') }}</option>
              <option value="off">{{ tr('hp.o_off') }}</option>
              <option value="on">{{ tr('hp.o_on') }}</option>
            </select>
          </label>
          <template v-else-if="kind === 'input_number'">
            <label class="field"><span>{{ tr('hp.f_min') }}</span><input v-model="fields.min" class="input" inputmode="decimal" placeholder="0" data-testid="helper-min" /></label>
            <label class="field"><span>{{ tr('hp.f_max') }}</span><input v-model="fields.max" class="input" inputmode="decimal" placeholder="100" data-testid="helper-max" /></label>
            <label class="field"><span>{{ tr('hp.f_step') }}</span><input v-model="fields.step" class="input" inputmode="decimal" placeholder="1" /></label>
            <label class="field"><span>{{ tr('hp.f_unit') }}</span><input v-model="fields.unit_of_measurement" class="input" placeholder="°C" /></label>
            <label class="field">
              <span>{{ tr('hp.f_shown_as') }}</span>
              <select v-model="fields.mode" class="input" data-testid="helper-mode">
                <option :value="undefined">{{ tr('hp.o_slider') }}</option>
                <option value="box">{{ tr('hp.o_box') }}</option>
              </select>
            </label>
            <label class="field"><span>{{ tr('hp.f_starts') }}</span><input v-model="fields.initial" class="input" inputmode="decimal" :placeholder="tr('hp.ph_last')" /></label>
          </template>
          <template v-else-if="kind === 'input_select'">
            <label class="field wide">
              <span>{{ tr('hp.f_options') }}</span>
              <textarea v-model="fields.options" class="input options" :placeholder="optionsExample" data-testid="helper-options"></textarea>
            </label>
            <label class="field">
              <span>{{ tr('hp.f_starts') }}</span>
              <select v-model="fields.initial" class="input" data-testid="helper-initial">
                <option :value="undefined">{{ tr('hp.o_last') }}</option>
                <option v-for="o in optionList" :key="o" :value="o">{{ o }}</option>
              </select>
            </label>
          </template>
          <template v-else-if="kind === 'input_text'">
            <label class="field"><span>{{ tr('hp.f_shortest') }}</span><input v-model="fields.min" class="input" inputmode="numeric" placeholder="0" /></label>
            <label class="field"><span>{{ tr('hp.f_longest') }}</span><input v-model="fields.max" class="input" inputmode="numeric" placeholder="100" /></label>
            <label class="field wide"><span>{{ tr('hp.f_pattern') }}</span><input v-model="fields.pattern" class="input" spellcheck="false" /></label>
            <label class="field">
              <span>{{ tr('hp.f_shown_as') }}</span>
              <select v-model="fields.mode" class="input">
                <option :value="undefined">{{ tr('hp.o_text') }}</option>
                <option value="password">{{ tr('hp.o_password') }}</option>
              </select>
            </label>
            <label class="field"><span>{{ tr('hp.f_starts') }}</span><input v-model="fields.initial" class="input" :placeholder="tr('hp.ph_last')" /></label>
          </template>
          <template v-else-if="kind === 'input_datetime'">
            <label class="field">
              <span>{{ tr('hp.f_holds') }}</span>
              <select v-model="fields.has" class="input" data-testid="helper-has">
                <option value="both">{{ tr('hp.o_both') }}</option>
                <option value="date">{{ tr('hp.o_date') }}</option>
                <option value="time">{{ tr('hp.o_time') }}</option>
              </select>
            </label>
            <label class="field">
              <span>{{ tr('hp.f_starts') }}</span>
              <input v-model="fields.initial" class="input" spellcheck="false" :placeholder="fields.has === 'time' ? '07:30:00' : fields.has === 'date' ? '2026-12-24' : '2026-12-24 07:30:00'" />
            </label>
          </template>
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
              <select v-model="fields.template_type" class="input" :disabled="!!editing" data-testid="helper-template-type">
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
              <select v-model="fields.group_type" class="input" :disabled="!!editing" data-testid="helper-group-type">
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
          <template v-else-if="kind === 'alarm'">
            <label class="field">
              <span>{{ editing && fields.has_code ? tr('al.f_new_code') : tr('al.f_code') }}</span>
              <input
                v-model="fields.code"
                class="input"
                type="password"
                autocomplete="new-password"
                :maxlength="ALARM_CODE.max"
                :placeholder="editing && fields.has_code ? tr('al.ph_keep_code') : tr('al.ph_no_code')"
                data-testid="alarm-code"
              />
            </label>
            <label v-if="editing && fields.has_code" class="check">
              <input type="checkbox" :checked="fields.remove_code === 'true'" data-testid="alarm-remove-code" @change="checkbox('remove_code', 'true')($event)" />
              {{ tr('al.remove_code') }}
            </label>
            <label class="check wide">
              <input type="checkbox" :checked="fields.code_arm_required !== 'false'" @change="checkbox('code_arm_required', 'false')($event)" />
              {{ tr('al.code_to_arm') }}
            </label>
            <p class="hint wide">{{ tr('al.code_hint', ALARM_CODE) }}</p>
            <fieldset v-for="[m, label] in ALARM_MODES" :key="m" class="field wide mode" :data-testid="`alarm-mode-${m}`">
              <legend>
                <label class="check">
                  <input type="checkbox" :checked="fields[`${m}_on`] === 'true'" @change="checkbox(`${m}_on`, 'true')($event)" />
                  {{ tr(label) }}
                </label>
              </legend>
              <template v-if="fields[`${m}_on`] === 'true'">
                <div class="times">
                  <label class="field"><span>{{ tr('al.f_arming') }}</span><input v-model="fields[`${m}_arming`]" class="input" inputmode="numeric" placeholder="60" /></label>
                  <label class="field"><span>{{ tr('al.f_delay') }}</span><input v-model="fields[`${m}_delay`]" class="input" inputmode="numeric" placeholder="60" /></label>
                  <label class="field"><span>{{ tr('al.f_trigger') }}</span><input v-model="fields[`${m}_trigger`]" class="input" inputmode="numeric" placeholder="120" /></label>
                </div>
                <div class="members" role="group" :aria-label="tr('al.watches', { mode: tr(label) })">
                  <p v-if="!sensorCandidates.length" class="hint">{{ tr('al.no_sensors') }}</p>
                  <label v-for="c in sensorCandidates" :key="c.id" class="check">
                    <input type="checkbox" :checked="watches(m, c.id)" @change="watchSensor(m, c.id, ($event.target as HTMLInputElement).checked)" />
                    {{ c.name }} <code class="eid">{{ c.id }}</code>
                  </label>
                </div>
              </template>
            </fieldset>
            <label class="check wide">
              <input type="checkbox" :checked="fields.disarm_after_trigger === 'true'" @change="checkbox('disarm_after_trigger', 'true')($event)" />
              {{ tr('al.disarm_after') }}
            </label>
            <label class="check wide">
              <input type="checkbox" :checked="fields.trigger_again !== 'false'" @change="checkbox('trigger_again', 'false')($event)" />
              {{ tr('al.trigger_again') }}
            </label>
            <p class="hint wide">{{ tr('al.alarm_hint') }}</p>
          </template>
          <template v-else-if="kind === 'counter'">
            <label class="field"><span>{{ tr('hp.f_start') }}</span><input v-model="fields.initial" class="input" inputmode="numeric" placeholder="0" /></label>
            <label class="field"><span>{{ tr('hp.f_step') }}</span><input v-model="fields.step" class="input" inputmode="numeric" placeholder="1" /></label>
            <label class="field"><span>{{ tr('hp.f_min') }}</span><input v-model="fields.minimum" class="input" inputmode="numeric" :placeholder="tr('hp.ph_none')" /></label>
            <label class="field"><span>{{ tr('hp.f_max') }}</span><input v-model="fields.maximum" class="input" inputmode="numeric" :placeholder="tr('hp.ph_none')" /></label>
            <label class="check wide">
              <input type="checkbox" :checked="fields.restore !== 'false'" @change="fields.restore = ($event.target as HTMLInputElement).checked ? '' : 'false'" />
              {{ tr('hp.keep_count') }}
            </label>
          </template>
          <p v-if="problem" class="err wide" role="alert">{{ problem }}</p>
          <p v-if="editing" class="hint wide">{{ tr('hp.edit_keeps') }}</p>
          <div class="wide actions">
            <button v-busy="creating" type="submit" class="btn btn-primary" data-testid="helper-create">
              <template v-if="editing"><Icon name="check" :size="18" />{{ tr('hp.save') }}</template>
              <template v-else><Icon name="plus" :size="18" />{{ makeLabel }}</template>
            </button>
            <button v-if="editing" type="button" class="btn" data-testid="helper-cancel" @click="stopEditing">{{ tr('gen.cancel') }}</button>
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
  /* Wide enough for the icon picker to say "Choose an icon" in full. */
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 230px), 1fr));
  gap: 12px;
}
.wide {
  grid-column: 1 / -1;
}
.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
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
.mode {
  display: grid;
  gap: 10px;
  border: var(--outline);
  border-radius: var(--radius-m);
  padding: 8px 12px 12px;
  margin: 0;
}
.mode legend {
  padding: 0 4px;
  font-weight: var(--weight-strong);
}
.times {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 150px), 1fr));
  gap: 10px;
}
.mode .members {
  display: grid;
  gap: 6px;
  max-height: 200px;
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
  font-weight: var(--weight-strong);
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
  font-weight: var(--weight-strong);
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
