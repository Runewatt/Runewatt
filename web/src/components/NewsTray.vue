<script setup lang="ts">
// The "N new" tray: what's new in Runewatt still to see, each with the way to it, what's been seen lately, and Mark
// all seen (with Undo on its note) or turning the pips off altogether.
import { nextTick, ref } from 'vue'
import { isNavigationFailure, NavigationFailureType, useRouter } from 'vue-router'
import Icon from './Icon.vue'
import Sheet from './Sheet.vue'
import { markAllSeenWithUndo, markSeen, news, newsTray, type NewThing, newsHistory, seenLately, setPointingOut, unseen, notesTitle, hasIntro } from '@/news'
import { newsDestination, waitForNewsTarget } from '@/newsDestinations'
import { useToasts } from '@/stores/toasts'
import { t, type Key } from '@/i18n'
import { vBusy } from '@/composables/busy'

// The way to a new thing is written in English; the steps the app already has names for are shown translated.
const STEP: Record<string, Key> = {
  Settings: 'nav.settings',
  Plugins: 'nav.plugins',
  Automations: 'nav.automations',
  Scripts: 'nav.scripts',
  Scenes: 'nav.scenes',
  Energy: 'nav.energy',
  'Quick actions': 'pal.dialog',
  'This device': 'settings.page.device',
  Voice: 'settings.page.voice',
  Accounts: 'settings.page.accounts',
  Helpers: 'settings.page.helpers',
  Appearance: 'settings.page.appearance',
  'Code cards': 'settings.page.code_cards',
  'Access tokens': 'settings.page.tokens',
}
const crumb = (n: NewThing) => n.crumb.map((s) => (STEP[s] ? t(STEP[s]) : s)).join(' › ')

const router = useRouter()
/** The new thing being opened. */
const busy = ref<string | null>(null)
let reveal = 0

function close() {
  newsTray.value = false
}
async function go(n: NewThing) {
  const destination = newsDestination(n)
  if (!destination || busy.value) return
  busy.value = n.id
  try {
    const to = router.resolve(destination.path)
    // Reopen a sheet or tab even when its previous URL is still in the address bar.
    const result = await router.push({ path: to.path, hash: to.hash, query: { ...to.query, reveal: `${Date.now()}-${++reveal}` } })
    if (result && !isNavigationFailure(result, NavigationFailureType.duplicated)) throw new Error('navigation failed')
    if (router.currentRoute.value.path !== to.path) throw new Error('navigation redirected')
    const arrived = router.currentRoute.value.fullPath
    close()
    await nextTick()
    if (destination.target) {
      const target = await waitForNewsTarget(destination.target)
      if (router.currentRoute.value.fullPath !== arrived) return
      if (!target) throw new Error('feature unavailable')
      target.scrollIntoView?.({ block: 'center' })
      target.focus({ preventScroll: true })
    }
    markSeen(n.id)
  } catch {
    useToasts().push(t('nt.open_failed'), 'error')
  } finally {
    busy.value = null
  }
}
</script>

<template>
  <Sheet :open="newsTray" labelledby="news-title" width="540px" @close="close">
    <div class="tray" data-testid="news-tray">
      <div class="top">
        <h2 id="news-title">{{ notesTitle }}</h2>
        <span v-if="unseen.length" class="count">{{ t('nt.to_see', { count: unseen.length }) }}</span>
        <button class="icon-btn" type="button" :aria-label="t('dr.close')" @click="close"><Icon name="close" /></button>
      </div>

      <div class="body">
        <ul v-if="unseen.length" class="rows">
          <li v-for="n in unseen" :key="n.id" :data-news="n.id">
            <span class="mark gold" aria-hidden="true" />
            <div class="what">
              <strong>{{ n.title }}</strong>
              <p>{{ n.body }}</p>
              <small>{{ crumb(n) }}</small>
            </div>
            <div class="actions">
              <button v-if="newsDestination(n)" type="button" class="btn btn-ghost there" v-busy="busy === n.id" :disabled="!!busy && busy !== n.id" @click="go(n)">{{ t('nt.take_me') }}</button>
              <button type="button" class="linkish" @click="markSeen(n.id)">{{ t('nt.got_it') }}</button>
            </div>
          </li>
        </ul>
        <p v-else class="none">{{ t(news.baseline ? 'nt.steps_seen' : 'nt.all_seen') }}</p>

        <template v-if="seenLately.length">
          <h3>{{ t('nt.seen_lately') }}</h3>
          <ul class="rows seen">
            <li v-for="n in seenLately" :key="n.id">
              <span class="mark ring" aria-hidden="true" />
              <div class="what">
                <strong>{{ n.title }}</strong>
                <small>{{ crumb(n) }}</small>
              </div>
              <button v-if="newsDestination(n)" type="button" class="btn btn-ghost there" v-busy="busy === n.id" :disabled="!!busy && busy !== n.id" @click="go(n)">{{ t('nt.look_again') }}</button>
            </li>
          </ul>
        </template>
        <details v-if="newsHistory.length" class="history" data-testid="news-history">
          <summary>{{ t('nt.history', { count: newsHistory.length }) }}</summary>
          <ul class="rows seen">
            <li v-for="n in newsHistory" :key="n.id" :data-history="n.id">
              <span class="mark ring" aria-hidden="true" />
              <div class="what">
                <strong>{{ n.title }}</strong>
                <p>{{ n.body }}</p>
                <small>{{ n.date }} · {{ crumb(n) }}</small>
              </div>
              <button v-if="newsDestination(n)" type="button" class="btn btn-ghost there" v-busy="busy === n.id" :disabled="!!busy && busy !== n.id" @click="go(n)">{{ t('nt.look_again') }}</button>
            </li>
          </ul>
        </details>
      </div>

      <footer>
        <button type="button" class="linkish" data-testid="news-pointing" @click="setPointingOut(news.off)">
          {{ news.off ? t(hasIntro ? 'nt.steps_point_out' : 'nt.point_out') : t(hasIntro ? 'nt.steps_stop_pointing' : 'nt.stop_pointing') }}
        </button>
        <button type="button" class="btn btn-primary" :disabled="!unseen.length" data-testid="news-mark-all" @click="markAllSeenWithUndo">
          {{ t('nt.mark_all') }}
        </button>
      </footer>
    </div>
  </Sheet>
</template>

<style scoped>
.tray {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-height: 100%;
  padding: 24px;
}
.top {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}
.top h2 {
  margin: 0;
  font-size: var(--t-xl);
}
/* Blend the notice color toward text for readable small labels. */
.count {
  color: color-mix(in srgb, var(--notice) 65%, var(--ink));
  font-size: var(--t-s);
  font-weight: var(--weight-label);
}
.icon-btn {
  margin-left: auto;
  background: none;
  border: 0;
  color: var(--ink-muted);
  cursor: pointer;
  padding: 4px;
}
.body {
  flex: 1 1 auto;
}
.rows {
  list-style: none;
  margin: 0;
  padding: 0;
}
.rows li {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  gap: 12px;
  align-items: start;
  padding: 10px 2px;
}
.rows li + li {
  border-top: 1px solid var(--line);
}
.what {
  display: grid;
  gap: 2px;
}
.what strong {
  font-weight: calc(var(--weight-label) + 50);
}
.what p {
  margin: 0;
  color: var(--ink-muted);
  font-size: var(--t-s);
  line-height: 1.4;
}
.what small {
  color: var(--ink-faint);
  font-size: var(--t-xs);
}
.mark {
  width: 10px;
  height: 10px;
  margin-top: 6px;
  border-radius: var(--radius-dot);
}
.mark.gold {
  background: var(--notice);
  outline: 1px solid color-mix(in srgb, var(--notice) 65%, var(--ink));
}
.mark.ring {
  border: 1.5px solid var(--ink-faint);
}

.there {
  white-space: nowrap;
}
.actions { display: grid; justify-items: end; gap: 8px; }
.history { margin-top: 20px; }
.history summary { cursor: pointer; color: var(--ink-muted); font-weight: var(--weight-label); padding-block: 8px; }
.there::after {
  content: ' →';
}
.seen .what strong {
  font-weight: 500;
  color: var(--ink-muted);
}
.none {
  margin: 6px 0 12px;
  color: var(--ink-muted);
}
h3 {
  margin: 16px 0 2px;
  font-size: var(--t-xs);
  font-weight: calc(var(--weight-label) + 50);
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--ink-faint);
}
footer {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding-top: 12px;
  border-top: 1px solid var(--line);
}
.linkish {
  border: 0;
  background: none;
  padding: 0;
  color: var(--ink-muted);
  font: inherit;
  font-size: var(--t-s);
  text-decoration: underline;
  text-underline-offset: 2px;
  cursor: pointer;
}
.linkish:hover {
  color: var(--ink);
}
@media (max-width: 540px) {
  .tray { padding: 20px 16px; }
  .rows li { grid-template-columns: auto minmax(0, 1fr); }
  .there, .actions { grid-column: 2; justify-self: start; }
}
</style>
