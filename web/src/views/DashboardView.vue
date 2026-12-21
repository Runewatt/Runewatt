<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { RouterLink, useRoute, useRouter } from 'vue-router'
import Icon from '@/components/Icon.vue'
import Sheet from '@/components/Sheet.vue'
import { ICONS, type IconName } from '@/components/icons'
import { useHass } from '@/stores/hass'
import DashboardCanvas from '@/dashboards/DashboardCanvas.vue'
import HomeHero from '@/dashboards/HomeHero.vue'
import WelcomeHero from '@/dashboards/WelcomeHero.vue'
import CrumbBar from '@/dashboards/CrumbBar.vue'
import { cardTitle, MAX_BADGES, MAX_EYEBROW_LEN, MAX_SUMMARY_IGNORE, MAX_TAGLINE_LEN } from '@/dashboards/model'
import { OPENING_CLASSES } from '@/dashboards/openings'
import { entityName } from '@/utils/entity'
import HomeDevices from '@/dashboards/HomeDevices.vue'
import ThemeSubtitle from '@/dashboards/ThemeSubtitle.vue'
import NewPip from '@/components/NewPip.vue'
import { markSeen } from '@/news'
import { isPlainText, splitTitle } from '@/themes/text'
import { MAX_TITLE_MARK_LEN } from '@/themes/schema'
import CardSheet from '@/dashboards/CardSheet.vue'
import ScreenMode from '@/dashboards/ScreenMode.vue'
import ThemePickerSheet from '@/dashboards/ThemePickerSheet.vue'
import NewDashboardSheet from '@/dashboards/NewDashboardSheet.vue'
import ShareSheet from '@/share/ShareSheet.vue'
import { relative } from '@/utils/time'
import { sharePath } from '@/share/link'
import { useDashboards } from '@/dashboards/store'
import { useUi } from '@/stores/ui'
import { usePhone } from '@/composables/usePhone'
import { SUMMARY_PARTS, type Card, type HouseSummary, type SummaryPart } from '@/dashboards/types'
import { t } from '@/i18n'
import { vRoving } from '@/composables/roving'
import { useBusy, vBusy } from '@/composables/busy'

const route = useRoute()
const router = useRouter()
const hass = useHass()
const store = useDashboards()
const ui = useUi()
const phone = usePhone()
// The menu's and the delete sheet's server work: the pressed item shows it, and stays up until it's done.
const busy = useBusy()

// A share link shows only the dashboards it was made for: the first at /share, others by id.
const shared = computed(() => (hass.mode === 'share' ? hass.share : null))
const routeId = computed(() => (typeof route.params.id === 'string' && route.params.id ? route.params.id : null))
const id = computed(() => {
  const s = shared.value
  if (!s) return routeId.value ?? 'home'
  return s.dashboards.find((d) => d.id === routeId.value)?.id ?? s.dashboards[0]?.id ?? ''
})
/** "Controls work" on the dashboard being shown. */
const sharedControl = computed(() => !!shared.value?.dashboards.find((d) => d.id === id.value)?.control)
// The tabs: every dashboard, or a link's own in its order (none for a link to just one).
const tabs = computed(() => {
  const s = shared.value
  if (!s) return store.list.map((d) => ({ ...d, to: d.dashboard_id === 'home' ? '/' : `/d/${d.dashboard_id}` }))
  if (s.dashboards.length < 2) return []
  const byId = new Map(store.list.map((d) => [d.dashboard_id, d]))
  return s.dashboards.flatMap((x) => {
    const d = byId.get(x.id)
    return d ? [{ ...d, to: sharePath(s, x.id) }] : []
  })
})
const dash = computed(() => store.current)
const theme = computed(() => store.themeFor(dash.value))
// The bar over every dashboard belongs to the house, not to one dashboard: it sits outside the
// dashboard's theme (the app theme styles it), and the home dashboard's theme picks tabs or a
// breadcrumb for all of them, so moving between dashboards never changes it. A link shows its own.
const barTheme = computed(() => {
  const home = store.list.find((d) => d.dashboard_id === 'home')
  return shared.value || !home ? theme.value : store.themeFor(home)
})
// Over a dashboard with a look of its own, the bar's parts get a surface so they stay readable.
const lifted = computed(() => !!dash.value?.theme || !!dash.value?.theme_overrides?.background)
const isHome = computed(() => dash.value?.id === 'home')
// A theme may ask for a breadcrumb with the home's status in place of the tabs (phones keep their app bar).
const crumbs = computed(() => barTheme.value?.bar === 'breadcrumb')
// Offline, a dashboard is the copy last opened here: nothing to edit, nothing to save it to.
const canEdit = computed(() => store.supported === true && !shared.value && !hass.offline)
const missing = ref(false)
const iconOf = (n?: string): IconName => (n && (n in ICONS || n.includes(':')) ? (n as IconName) : 'dashboard')

async function load() {
  missing.value = false
  try {
    await store.open(id.value)
  } catch {
    if (shared.value) missing.value = true
    else if (id.value !== 'home') void router.replace('/')
  }
}
onMounted(() => {
  if (hass.ready || hass.offline) void load()
  window.addEventListener('keydown', onKey)
  window.addEventListener('beforeunload', onBeforeUnload)
})
onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKey)
  window.removeEventListener('beforeunload', onBeforeUnload)
})
watch(() => hass.ready, (r) => r && void load())
// A link opened at a dashboard it doesn't cover: show the address of the one it opens.
watch(
  [shared, routeId],
  ([s, r]) => {
    if (s && r && !s.dashboards.some((d) => d.id === r)) void router.replace('/share')
  },
  { immediate: true },
)
watch(id, () => void load())
// A shared dashboard was edited: the link reconnected, show the new version (and names).
watch(
  () => hass.shareEpoch,
  () => {
    if (!hass.ready) return
    void store.refreshList()
    void load()
  },
)

function onBeforeUnload(e: BeforeUnloadEvent) {
  if (store.editing && store.dirty) e.preventDefault()
}
function onKey(e: KeyboardEvent) {
  if (!store.editing) return
  const mod = e.metaKey || e.ctrlKey
  const inField = /^(INPUT|TEXTAREA|SELECT)$/.test((e.target as HTMLElement)?.tagName ?? '')
  if (mod && e.key.toLowerCase() === 'z' && !inField) {
    e.preventDefault()
    if (e.shiftKey) store.redo()
    else store.undo()
  } else if (mod && e.key.toLowerCase() === 's') {
    e.preventDefault()
    void store.saveDraft()
  }
}

// ---- sheets ----
const cardSheet = ref<{ section: string; card: Card | null } | null>(null)
// Screen mode: the dashboard's chosen card over the whole page. Signed-in people can step out of it
// (until they open the dashboard again); a share link can't.
const screenLeft = ref(false)
watch(id, () => (screenLeft.value = false))
const screenCard = computed<Card | null>(() => {
  const want = dash.value?.screen?.card
  if (!want || store.editing || screenLeft.value) return null
  for (const s of dash.value!.sections) for (const c of s.cards) if (c.id === want) return c
  return null
})
const allCards = computed(() => (dash.value?.sections ?? []).flatMap((s) => s.cards))
function setScreen(card: string) {
  markSeen('slideshow')
  store.mutate((d) => {
    if (card) d.screen = { card }
    else delete d.screen
  })
}
function setColumns(n: number) {
  store.mutate((d) => {
    if (n > 1) d.columns = n
    else delete d.columns
  })
}
const themeSheet = ref(false)
const newSheet = ref(false)
const shareSheet = ref(false)
// The phone menu's "New dashboard" asks for the sheet through the ui store.
watch(
  [() => ui.newDashboard, canEdit],
  ([want, can]) => {
    if (!want || !can) return
    ui.newDashboard = false
    newSheet.value = true
  },
  { immediate: true },
)
const confirmDelete = ref(false)
const menuOpen = ref(false)
// Close the actions menu on a tap or click anywhere outside it.
const menuWrap = ref<HTMLElement | null>(null)
function onPointerAway(e: PointerEvent) {
  if (menuWrap.value && !menuWrap.value.contains(e.target as Node)) menuOpen.value = false
}
watch(menuOpen, (open) => {
  if (open) document.addEventListener('pointerdown', onPointerAway, true)
  else document.removeEventListener('pointerdown', onPointerAway, true)
})
onBeforeUnmount(() => document.removeEventListener('pointerdown', onPointerAway, true))
// Esc closes the menu and puts focus back on its button; Tab out of it closes it too.
const menuButton = ref<HTMLButtonElement | null>(null)
function closeMenu() {
  menuOpen.value = false
  menuButton.value?.focus()
}
function onMenuFocusOut(e: FocusEvent) {
  if (menuOpen.value && menuWrap.value && !menuWrap.value.contains(e.relatedTarget as Node | null)) menuOpen.value = false
}
const takenIds = computed(() => dash.value?.sections.flatMap((s) => s.cards.map((c) => c.id)) ?? [])

function saveCard(c: Card) {
  if (!cardSheet.value) return
  store.upsertCard(cardSheet.value.section, c)
  cardSheet.value = null
}
function pickTheme(ref: string | null) {
  themeSheet.value = false
  if (store.editing) store.setTheme(ref)
  else {
    store.beginEdit()
    store.setTheme(ref)
    void store.saveDraft()
  }
}
function openTheme() {
  void store.refreshThemes()
  themeSheet.value = true
}
function duplicate() {
  return busy.run('duplicate', async () => {
    const d = await store.duplicate(id.value)
    menuOpen.value = false
    if (d) void router.push(`/d/${d.id}`)
  })
}
async function exportIt() {
  const doc = await busy.run('export', () => store.exportDoc(id.value))
  menuOpen.value = false
  if (!doc) return
  const url = URL.createObjectURL(new Blob([JSON.stringify(doc, null, 2)], { type: 'application/json' }))
  const a = document.createElement('a')
  a.href = url
  a.download = `${doc.dashboard.id}.runewatt-dashboard.json`
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
function removeIt() {
  return busy.run('remove', async () => {
    const ok = await store.remove(id.value)
    confirmDelete.value = false
    if (ok) {
      if (id.value === 'home') await load()
      else void router.push('/')
    }
  })
}
function created(newId: string) {
  newSheet.value = false
  void router.push(`/d/${newId}`)
}
function rename(ev: Event) {
  const v = (ev.target as HTMLInputElement).value.trim().slice(0, 60)
  if (!v) return
  store.mutate((d) => {
    d.title = v
    // A mark the new name no longer holds would color nothing: let it go with the old name.
    if (d.title_mark && !v.includes(d.title_mark)) delete d.title_mark
  })
}
// The welcome header's two lines; an empty line is let go, and so is a header with neither.
function setHero(key: 'eyebrow' | 'tagline', ev: Event) {
  markSeen('home-cards')
  const el = ev.target as HTMLInputElement
  const v = el.value.trim()
  const max = key === 'eyebrow' ? MAX_EYEBROW_LEN : MAX_TAGLINE_LEN
  if (v && !isPlainText(v, max)) return void (el.value = dash.value?.hero?.[key] ?? '')
  store.mutate((d) => {
    const h = { ...(d.hero ?? {}) }
    if (v) h[key] = v
    else delete h[key]
    d.hero = h
  })
}
// The house summary headline: on the home dashboard unless hidden, on another dashboard once it is turned on there.
const showSummary = computed(() => !!dash.value && !dash.value.summary?.hidden && (isHome.value || !!dash.value.summary))
const summaryParts = computed(() => new Set<SummaryPart>(dash.value?.summary?.parts ?? SUMMARY_PARTS))
function setSummary(f: (s: HouseSummary) => void) {
  store.mutate((d) => {
    const s: HouseSummary = { ...(d.summary ?? {}) }
    f(s)
    for (const k of Object.keys(s) as (keyof HouseSummary)[]) if (s[k] === undefined || (Array.isArray(s[k]) && k === 'ignore' && !s[k]!.length)) delete s[k]
    if (s.parts && s.parts.length === SUMMARY_PARTS.length) delete s.parts
    // The home dashboard shows it with no settings; another dashboard needs the key to show it at all.
    if (d.id === 'home' && !Object.keys(s).length) delete d.summary
    else d.summary = s
  })
}
function toggleSummary(ev: Event) {
  const on = (ev.target as HTMLInputElement).checked
  setSummary((s) => (s.hidden = on ? undefined : true))
}
function toggleSummaryPart(p: SummaryPart, ev: Event) {
  const on = (ev.target as HTMLInputElement).checked
  setSummary((s) => (s.parts = SUMMARY_PARTS.filter((x) => (x === p ? on : summaryParts.value.has(x)))))
}
function setSummaryTemp(k: 'inside' | 'outside', ev: Event) {
  const v = (ev.target as HTMLSelectElement).value
  setSummary((s) => (s[k] = v || undefined))
}
function ignoreInSummary(ev: Event) {
  const el = ev.target as HTMLSelectElement
  const id = el.value
  el.value = ''
  if (id) setSummary((s) => (s.ignore = [...new Set([...(s.ignore ?? []), id])].slice(0, MAX_SUMMARY_IGNORE)))
}
function unignoreInSummary(id: string) {
  setSummary((s) => (s.ignore = (s.ignore ?? []).filter((x) => x !== id)))
}
const nameOf = (id: string) => (hass.entities[id] ? entityName(hass.entities[id]!) : id)
const byName = (ids: string[]) => ids.map((id) => ({ id, name: nameOf(id) })).sort((a, b) => a.name.localeCompare(b.name))
const tempChoices = computed(() => {
  if (!store.editing) return { inside: [], outside: [] }
  const ents = hass.entityList
  const sensors = ents.filter((e) => e.entity_id.startsWith('sensor.') && e.attributes.device_class === 'temperature').map((e) => e.entity_id)
  return {
    inside: byName([...ents.filter((e) => e.entity_id.startsWith('climate.') && typeof e.attributes.current_temperature === 'number').map((e) => e.entity_id), ...sensors]),
    outside: byName([...ents.filter((e) => e.entity_id.startsWith('weather.')).map((e) => e.entity_id), ...sensors]),
  }
})
// What the summary can mention by name: lights, doors and windows, and locks.
const ignoreChoices = computed(() => {
  if (!store.editing) return []
  const left = new Set(dash.value?.summary?.ignore ?? [])
  return byName(
    hass.entityList
      .filter((e) => !left.has(e.entity_id) && (e.entity_id.startsWith('light.') || e.entity_id.startsWith('lock.') || (e.entity_id.startsWith('binary_sensor.') && OPENING_CLASSES.has(String(e.attributes.device_class)))))
      .map((e) => e.entity_id),
  )
})
// The live chips over the sections (`badges`): removed with their ✕, added by name or entity id.
const badgeChoices = computed(() => {
  if (!store.editing) return []
  const have = new Set(dash.value?.badges ?? [])
  return byName(hass.entityList.filter((e) => !have.has(e.entity_id)).map((e) => e.entity_id))
})
function addBadge(ev: Event) {
  const el = ev.target as HTMLInputElement
  const v = el.value.trim()
  const id = hass.entities[v] ? v : badgeChoices.value.find((o) => o.name.toLowerCase() === v.toLowerCase())?.id
  if (!id) return
  el.value = ''
  store.mutate((d) => {
    const list = d.badges ?? []
    if (!list.includes(id) && list.length < MAX_BADGES) d.badges = [...list, id]
  })
}
function removeBadge(id: string) {
  store.mutate((d) => {
    const list = (d.badges ?? []).filter((x) => x !== id)
    if (list.length) d.badges = list
    else delete d.badges
  })
}
function toggleHero(ev: Event) {
  markSeen('home-cards')
  const on = (ev.target as HTMLInputElement).checked
  store.mutate((d) => {
    if (on) d.hero = d.hero ?? {}
    else delete d.hero
  })
}
// The headline around its marked span, which the theme colors (theme `text.mark`).
const titleParts = computed(() => (dash.value ? splitTitle(dash.value.title, dash.value.title_mark) : null))
function setTitleMark(ev: Event) {
  markSeen('theme-text')
  const el = ev.target as HTMLInputElement
  const v = el.value.trim()
  if (!v) store.mutate((d) => delete d.title_mark)
  else if (isPlainText(v, MAX_TITLE_MARK_LEN)) store.mutate((d) => (d.title_mark = v))
  else el.value = dash.value?.title_mark ?? ''
}
</script>

<template>
  <div class="view">
    <nav v-if="dash && !screenCard" class="bar" :class="{ crumbbar: crumbs, lifted }" :aria-label="t('nav.dashboards')">
      <CrumbBar v-if="crumbs" :tabs="tabs" :current="id" :title="dash.title" :can-add="canEdit && !store.editing" @add="newSheet = true" />
      <div v-else-if="tabs.length" class="tabs">
        <RouterLink
          v-for="d in tabs"
          :key="d.dashboard_id"
          :to="d.to"
          class="tab"
          :aria-current="d.dashboard_id === id ? 'page' : undefined"
          :class="{ on: d.dashboard_id === id }"
        >
          <Icon :name="iconOf(d.icon)" :size="16" />
          {{ d.title }}
        </RouterLink>
        <button v-if="canEdit && !store.editing" class="tab add" type="button" :aria-label="t('nav.new_dashboard')" @click="newSheet = true"><Icon name="plus" :size="16" /></button>
      </div>
      <Teleport to="#appbar-actions" defer :disabled="!phone || !!shared">
        <div v-if="canEdit && !store.editing" class="acts">
          <button v-if="!phone && !crumbs" class="btn btn-small btn-ghost" type="button" @click="newSheet = true">{{ t('db.suggestions') }}</button>
          <button v-if="!phone && !crumbs" class="btn btn-small btn-ghost" type="button" @click="openTheme"><Icon name="brush" :size="16" /> {{ t('db.theme') }}</button>
          <button v-if="phone || crumbs" class="icon-btn" type="button" :aria-label="t('db.edit_dash')" @click="store.beginEdit()"><Icon name="edit" :size="20" /></button>
          <button v-else class="btn btn-small" type="button" @click="store.beginEdit()"><Icon name="edit" :size="16" /> {{ t('db.edit') }}</button>
          <div ref="menuWrap" class="menu-wrap" @focusout="onMenuFocusOut">
            <button ref="menuButton" class="icon-btn" type="button" :aria-label="t('db.more')" aria-haspopup="menu" :aria-expanded="menuOpen" @click="menuOpen = !menuOpen"><Icon name="more" /></button>
            <template v-if="menuOpen">
              <div class="menu" role="menu" v-roving @keydown.esc="closeMenu">
                <button v-if="phone || crumbs" role="menuitem" type="button" @click="(menuOpen = false), openTheme()"><Icon name="brush" :size="16" /> {{ t('db.theme') }}</button>
                <button v-if="crumbs && !phone" role="menuitem" type="button" @click="(menuOpen = false), (newSheet = true)"><Icon name="sparkle" :size="16" /> {{ t('db.suggestions') }}</button>
                <button v-if="dash.screen" role="menuitem" type="button" @click="(menuOpen = false), (screenLeft = false)"><Icon name="image" :size="16" /> {{ t('scm.show') }}</button>
                <button role="menuitem" type="button" @click="(menuOpen = false), (shareSheet = true)"><Icon name="link" :size="16" /> {{ t('db.share') }}</button>
                <button role="menuitem" type="button" v-busy="busy.is('duplicate')" @click="duplicate"><Icon name="copy" :size="16" /> {{ t('db.duplicate') }}</button>
                <button role="menuitem" type="button" :disabled="dash.generated" v-busy="busy.is('export')" @click="exportIt"><Icon name="download" :size="16" /> {{ t('db.export') }}</button>
                <button v-if="!dash.generated" role="menuitem" type="button" class="danger" @click="(menuOpen = false), (confirmDelete = true)">
                  <Icon :name="isHome ? 'restart' : 'trash'" :size="16" /> {{ isHome ? t('db.reset_auto') : t('gen.delete') }}
                </button>
              </div>
            </template>
          </div>
        </div>
      </Teleport>
    </nav>
    <ScreenMode v-if="dash && screenCard" :can-exit="!shared" @exit="screenLeft = true">
      <DashboardCanvas :dashboard="dash" :theme="theme" :resolve-asset="store.resolveAsset" :only="screenCard" />
    </ScreenMode>
    <DashboardCanvas v-else-if="dash" :dashboard="dash" :theme="theme" :editing="store.editing" :resolve-asset="store.resolveAsset" @edit-card="(section, card) => (cardSheet = { section, card })">
      <template #before>
        <p v-if="shared" class="shared-pill">
          <Icon :name="sharedControl ? 'power' : 'eye'" :size="14" />
          {{ sharedControl ? t('db.shared_control') : t('db.shared_view') }}
          <template v-if="shared.expires_at"> · {{ t('db.ends', { when: relative(shared.expires_at, '') }) }}</template>
        </p>
        <WelcomeHero v-if="dash.hero && !store.editing" :dashboard="dash" />
        <HomeHero v-else-if="showSummary && !store.editing && !shared" :options="dash.summary" />
        <div v-else class="title-row">
          <input v-if="store.editing" class="title-input" :value="dash.title" :aria-label="t('db.name')" maxlength="60" @change="rename" />
          <h1 v-else class="dtitle">
            <template v-if="titleParts">{{ titleParts[0] }}<span class="title-mark">{{ titleParts[1] }}</span>{{ titleParts[2] }}</template>
            <template v-else>{{ dash.title }}</template>
          </h1>
          <ThemeSubtitle v-if="!store.editing" />
          <label v-if="store.editing" class="mark-field">
            <span>{{ t('db.title_mark') }}<NewPip id="theme-text" /></span>
            <input type="text" :value="dash.title_mark ?? ''" :placeholder="t('db.title_mark_hint')" :maxlength="MAX_TITLE_MARK_LEN" @change="setTitleMark" />
          </label>
          <div v-if="store.editing" class="mark-field hero-fields">
            <label class="check"><input type="checkbox" :checked="!!dash.hero" @change="toggleHero" /> {{ t('db.hero') }}<NewPip id="home-cards" /></label>
            <template v-if="dash.hero">
              <input type="text" :value="dash.hero.eyebrow ?? ''" :aria-label="t('db.hero_eyebrow')" :placeholder="t('db.hero_eyebrow')" :maxlength="MAX_EYEBROW_LEN" @change="(e) => setHero('eyebrow', e)" />
              <input type="text" :value="dash.hero.tagline ?? ''" :aria-label="t('db.hero_tagline')" :placeholder="t('db.hero_tagline')" :maxlength="MAX_TAGLINE_LEN" @change="(e) => setHero('tagline', e)" />
            </template>
          </div>
          <div v-if="store.editing && !shared" class="mark-field hero-fields summary-fields">
            <label class="check"><input type="checkbox" :checked="showSummary" @change="toggleSummary" /> {{ t('db.summary') }}</label>
            <template v-if="showSummary">
              <span v-if="dash.hero" class="quiet">{{ t('db.summary_under_hero') }}</span>
              <label v-for="p in SUMMARY_PARTS" :key="p" class="check"
                ><input type="checkbox" :checked="summaryParts.has(p)" @change="(e) => toggleSummaryPart(p, e)" /> {{ t(`db.summary_${p}`) }}</label
              >
              <select v-if="summaryParts.has('temperature')" :value="dash.summary?.inside ?? ''" :aria-label="t('db.summary_inside')" @change="(e) => setSummaryTemp('inside', e)">
                <option value="">{{ t('db.summary_inside') }}: {{ t('db.summary_auto') }}</option>
                <option v-for="o in tempChoices.inside" :key="o.id" :value="o.id">{{ t('db.summary_inside') }}: {{ o.name }}</option>
              </select>
              <select v-if="summaryParts.has('temperature')" :value="dash.summary?.outside ?? ''" :aria-label="t('db.summary_outside')" @change="(e) => setSummaryTemp('outside', e)">
                <option value="">{{ t('db.summary_outside') }}: {{ t('db.summary_auto') }}</option>
                <option v-for="o in tempChoices.outside" :key="o.id" :value="o.id">{{ t('db.summary_outside') }}: {{ o.name }}</option>
              </select>
              <select v-if="ignoreChoices.length && (dash.summary?.ignore?.length ?? 0) < MAX_SUMMARY_IGNORE" value="" :aria-label="t('db.summary_ignore')" @change="ignoreInSummary">
                <option value="">{{ t('db.summary_ignore') }}</option>
                <option v-for="o in ignoreChoices" :key="o.id" :value="o.id">{{ o.name }}</option>
              </select>
              <button v-for="id in dash.summary?.ignore ?? []" :key="id" type="button" class="ignored" :aria-label="t('db.summary_unignore', { name: nameOf(id) })" @click="unignoreInSummary(id)">
                {{ nameOf(id) }} <Icon name="close" :size="12" />
              </button>
            </template>
          </div>
          <div v-if="store.editing" class="mark-field hero-fields summary-fields">
            <span>{{ t('db.badges') }}</span>
            <button v-for="id in dash.badges ?? []" :key="id" type="button" class="ignored" :aria-label="t('db.badge_remove', { name: nameOf(id) })" @click="removeBadge(id)">
              {{ nameOf(id) }} <Icon name="close" :size="12" />
            </button>
            <template v-if="(dash.badges?.length ?? 0) < MAX_BADGES">
              <input type="search" list="badge-choices" :placeholder="t('db.badge_add')" :aria-label="t('db.badge_add')" @change="addBadge" />
              <datalist id="badge-choices">
                <option v-for="o in badgeChoices" :key="o.id" :value="o.id">{{ o.name }}</option>
              </datalist>
            </template>
          </div>
        </div>
        <p v-if="store.editing && dash.id === 'home' && store.stored?.generated" class="note">
          {{ t('db.auto_note', { reset: t('db.reset_auto') }) }}
        </p>
      </template>

      <div v-if="!dash.sections.some((s) => s.cards.length) && !store.editing" class="empty">
        <Icon v-if="!isHome || !dash.generated" name="dashboard" :size="32" />
        <template v-if="shared">
          <h2>{{ t('db.empty_shared_title') }}</h2>
          <p>{{ t('db.empty_shared') }}</p>
        </template>
        <HomeDevices v-else-if="isHome && dash.generated" />
        <template v-else>
          <h2>{{ t('db.empty_title') }}</h2>
          <p>{{ t('db.empty') }}</p>
          <button class="btn btn-primary" type="button" @click="store.beginEdit()">{{ t('db.add_cards') }}</button>
        </template>
      </div>
      <button v-if="store.editing" class="add-section" type="button" @click="store.addSection()"><Icon name="plus" :size="18" /> {{ t('db.add_section') }}</button>
    </DashboardCanvas>
    <div v-else-if="hass.offline" class="empty" data-testid="dashboard-not-kept">
      <Icon name="cloud" :size="32" />
      <h2>{{ hass.stale ? t('db.unsaved_one_title') : t('db.unsaved_title') }}</h2>
      <p>{{ t(hass.stale ? 'db.unsaved_one' : 'db.unsaved', { home: hass.config?.location_name ?? t('cb.your_server') }) }}</p>
    </div>
    <div v-else-if="!hass.ready || store.loading" class="loading" aria-busy="true">{{ shared ? t('gen.loading') : t('db.loading_home') }}</div>
    <div v-else-if="missing" class="empty">
      <Icon name="dashboard" :size="32" />
      <h2>{{ t('db.removed_title') }}</h2>
      <p>{{ t('db.removed') }}</p>
    </div>

    <Transition name="dock">
      <div v-if="store.editing" class="dock" role="toolbar" :aria-label="t('dv.editing_dock')">
        <span class="editing-label"><span class="dot" aria-hidden="true"></span> {{ t('db.editing') }}</span>
        <button class="icon-btn" type="button" :disabled="!store.canUndo" :aria-label="t('nt.undo')" :title="t('db.undo_tip')" @click="store.undo()"><Icon name="undo" /></button>
        <button class="icon-btn" type="button" :disabled="!store.canRedo" :aria-label="t('gen.redo')" :title="t('db.redo_tip')" @click="store.redo()"><Icon name="redo" /></button>
        <span v-if="!phone" class="sep" aria-hidden="true"></span>
        <select v-if="!phone" class="dock-select" :value="dash?.columns ?? 1" :aria-label="t('db.layout')" :title="t('db.layout_tip')" @change="(e) => setColumns(Number((e.target as HTMLSelectElement).value))">
          <option v-for="n in 4" :key="n" :value="n">{{ n === 1 ? t('db.stacked') : t('db.across', { count: n }) }}</option>
        </select>
        <select class="dock-select" :value="dash?.screen?.card ?? ''" :aria-label="t('scm.pick')" :title="t('scm.pick_tip')" data-testid="screen-pick" @change="(e) => setScreen((e.target as HTMLSelectElement).value)">
          <option value="">{{ t('scm.off') }}</option>
          <option v-for="c in allCards" :key="c.id" :value="c.id">{{ t('scm.card', { card: c.title || cardTitle(c.type) }) }}</option>
        </select>
        <button v-if="phone" class="icon-btn" type="button" :aria-label="t('db.theme')" @click="openTheme"><Icon name="brush" /></button>
        <button v-else class="btn btn-small btn-ghost" type="button" @click="openTheme"><Icon name="brush" :size="16" /> {{ t('db.theme') }}</button>
        <button class="btn btn-small btn-ghost" type="button" @click="store.cancelEdit()">{{ t('gen.cancel') }}</button>
        <button class="btn btn-small btn-primary" type="button" v-busy="store.saving" @click="store.saveDraft()">{{ store.dirty ? t('gen.save') : t('gen.done') }}</button>
      </div>
    </Transition>

    <CardSheet :open="!!cardSheet" :card="cardSheet?.card ?? null" :taken-ids="takenIds" @close="cardSheet = null" @save="saveCard" />
    <ThemePickerSheet :open="themeSheet" :current="dash?.theme" @close="themeSheet = false" @pick="pickTheme" />
    <NewDashboardSheet :open="newSheet" @close="newSheet = false" @created="created" />
    <ShareSheet v-if="dash" :open="shareSheet" :dashboard-id="dash.id" :title="dash.title" :generated="!!dash.generated" @close="shareSheet = false" />
    <Sheet :open="confirmDelete" labelledby="del-title" width="420px" @close="confirmDelete = false">
      <div class="confirm">
        <h2 id="del-title">{{ isHome ? t('db.reset_q', { name: dash?.title ?? t('nav.home') }) : t('db.delete_q', { name: dash?.title ?? '' }) }}</h2>
        <p>{{ isHome ? t('db.reset_body') : t('db.delete_body') }}</p>
        <div class="row">
          <button class="btn btn-ghost" type="button" data-autofocus @click="confirmDelete = false">{{ t('gen.cancel') }}</button>
          <button class="btn btn-danger" type="button" v-busy="busy.is('remove')" @click="removeIt">{{ isHome ? t('gen.reset') : t('gen.delete') }}</button>
        </div>
      </div>
    </Sheet>
  </div>
</template>

<style scoped>
.view {
  max-width: 1280px;
}
.bar {
  position: relative;
  z-index: 2;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  margin-bottom: 26px;
}
.tabs {
  display: flex;
  gap: 4px;
  overflow-x: auto;
  scrollbar-width: none;
  padding: 3px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--surface) 82%, transparent);
  backdrop-filter: blur(8px);
  max-width: 100%;
}
.tab {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-height: 36px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  white-space: nowrap;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  color: var(--ink-muted);
  text-decoration: none;
  transition: background-color 160ms, color 160ms;
}
.tab:hover {
  color: var(--ink);
}
.tab.on {
  background: var(--chosen);
  color: var(--chosen-ink);
}
.tab.add {
  padding: 0 10px;
}
.acts {
  display: flex;
  align-items: center;
  gap: 6px;
}
.acts .btn-ghost {
  background: color-mix(in oklab, var(--surface) 70%, transparent);
}
.menu-wrap {
  position: relative;
}

.menu {
  position: absolute;
  right: 0;
  top: calc(100% + 6px);
  z-index: 30;
  display: grid;
  min-width: 200px;
  padding: 6px;
  border-radius: var(--radius-m);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  box-shadow: var(--elev-2);
  border: 1px solid var(--line);
}
.menu button {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 12px;
  border-radius: 8px;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  text-align: left;
}
.menu button:hover {
  background: var(--surface-2);
}
.menu button[disabled] {
  opacity: 0.45;
}
.menu .danger {
  color: var(--danger);
}
.title-row {
  margin: 4px 0 30px;
}
.shared-pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 10px;
  padding: 5px 12px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  color: var(--ink-muted);
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
}
.dtitle,
.title-input {
  font-family: var(--font-display);
  font-weight: var(--display-weight, 650);
  letter-spacing: calc(var(--tracking, 0em) - 0.02em);
  text-transform: var(--title-transform, none);
  font-size: clamp(2rem, 4.6vw, 3.4rem);
  line-height: 1.05;
}
.title-mark {
  color: var(--title-mark, inherit);
}
.mark-field {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 10px;
  font-size: var(--t-s);
  color: var(--ink-muted);
}
.hero-fields .check {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.hero-fields input[type='checkbox'] {
  flex: none;
}
.summary-fields select {
  max-width: 18rem;
  padding: 6px 10px;
  border-radius: var(--radius-s, 8px);
  border: 1px solid var(--line);
  background: var(--surface);
  color: var(--ink);
  font: inherit;
}
.summary-fields .quiet {
  flex-basis: 100%;
}
.summary-fields .ignored {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 4px 10px;
  border-radius: var(--radius-pill);
  border: 1px solid var(--line);
  color: var(--ink);
  font: inherit;
}
.summary-fields .ignored:hover {
  border-color: var(--accent);
}
.bar.crumbbar {
  flex-wrap: nowrap;
  gap: 24px;
  padding-bottom: 22px;
  margin-bottom: 36px;
  border-bottom: 1px solid var(--line);
}
.crumbbar .acts {
  flex: none;
}
.lifted .acts {
  padding: 3px;
  border-radius: var(--radius-pill);
  background: color-mix(in oklab, var(--surface) 82%, transparent);
  backdrop-filter: blur(8px);
}
.bar.crumbbar.lifted {
  padding: 10px 16px;
  border-radius: var(--radius-l, 16px);
  border-bottom: 0;
  background: color-mix(in oklab, var(--surface) 82%, transparent);
  backdrop-filter: blur(8px);
}
.bar.crumbbar.lifted .acts {
  padding: 0;
  background: none;
  backdrop-filter: none;
}
.mark-field input:not([type='checkbox']) {
  flex: 1 1 14rem;
  max-width: 24rem;
  padding: 6px 10px;
  border-radius: var(--radius-s, 8px);
  border: 1px solid var(--line);
  background: var(--surface);
  color: var(--ink);
  font: inherit;
}
.title-input {
  width: 100%;
  background: transparent;
  color: var(--ink);
  border: none;
  border-bottom: 2px dashed var(--line);
}
.title-input:focus {
  outline: none;
  border-bottom-color: var(--accent);
}
.note {
  margin: -14px 0 28px;
  max-width: 62ch;
  color: var(--ink-muted);
  font-size: var(--t-s);
}
.empty {
  display: grid;
  justify-items: start;
  gap: 10px;
  max-width: 420px;
  padding: 32px 0;
  color: var(--ink-muted);
}
.empty h2 {
  color: var(--ink);
}
.add-section {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  width: 100%;
  min-height: 64px;
  border-radius: var(--radius-l);
  border: 1.5px dashed color-mix(in oklab, var(--ink) 30%, transparent);
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  margin-bottom: 40px;
}
.add-section:hover {
  border-color: var(--accent);
  color: var(--ink);
}
.loading {
  color: var(--ink-muted);
}
.dock {
  position: fixed;
  left: calc(50% + var(--nav-w) / 2);
  bottom: 22px;
  transform: translateX(-50%);
  z-index: 60;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 6px 6px 16px;
  border-radius: var(--radius-pill);
  background: var(--surface);
  backdrop-filter: var(--surface-filter);
  -webkit-backdrop-filter: var(--surface-filter);
  color: var(--ink);
  border: 1px solid var(--line);
  box-shadow: var(--elev-2), 0 18px 50px color-mix(in oklab, var(--shadow) 30%, transparent);
}
.dock-select {
  min-height: 34px;
  padding: 0 10px;
  border-radius: var(--radius-pill);
  background: var(--surface-2);
  color: var(--ink);
  border: 1px solid var(--line);
  font: inherit;
  font-size: var(--t-s);
}
.editing-label {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  margin-right: 6px;
}
.dot {
  width: 8px;
  height: 8px;
  border-radius: var(--radius-dot);
  background: var(--accent);
  box-shadow: 0 0 0 4px var(--accent-soft);
}
.sep {
  width: 1px;
  height: 22px;
  background: var(--line);
  margin: 0 4px;
}
.dock-enter-active,
.dock-leave-active {
  transition: transform 260ms var(--ease-spring), opacity 200ms;
}
.dock-enter-from,
.dock-leave-to {
  transform: translate(-50%, 24px);
  opacity: 0;
}
.confirm {
  display: grid;
  gap: 12px;
  padding: 26px;
}
.confirm h2 {
  font-size: var(--t-xl);
}
.confirm p {
  color: var(--ink-muted);
}
.confirm .row {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}
@media (max-width: 760px), (max-height: 500px) and (pointer: coarse) {
  /* The phone menu lists the dashboards; their actions are in the app bar. */
  .bar {
    display: none;
  }
  /* Edge to edge: the screen-mode menu takes what's left and shortens its words, so Save stays on screen. */
  .dock {
    left: 12px;
    right: 12px;
    bottom: calc(14px + env(safe-area-inset-bottom));
    transform: none;
    gap: 4px;
    padding-left: 6px;
  }
  .dock .icon-btn {
    width: 40px;
    height: 40px;
    flex: none;
  }
  .dock .btn {
    min-height: 40px;
    flex: none;
  }
  .dock-select {
    flex: 1 1 0;
    min-width: 0;
    min-height: 40px;
    text-overflow: ellipsis;
  }
  .dock-enter-from,
  .dock-leave-to {
    transform: translateY(24px);
  }
  .editing-label {
    display: none;
  }
}
</style>
