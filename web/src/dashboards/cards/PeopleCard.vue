<script setup lang="ts">
// Who's home: each person on the card, with their picture (or initials), where they are and
// since when. Pictures only load from this server (map.ts `homePath`), so a shared dashboard
// never asks another site for anything.
import { computed } from 'vue'
import type { Card } from '../types'
import { useHass } from '@/stores/hass'
import { useUi } from '@/stores/ui'
import { useNow } from '@/composables/useNow'
import { t } from '@/i18n'
import { entityName, relativeTime } from '@/utils/entity'
import { homePath } from '../map'

const props = defineProps<{ card: Card }>()
const hass = useHass()
const ui = useUi()
const now = useNow(30_000)

type Where = 'home' | 'away' | 'zone' | 'unknown'

/** A person's initials, for when there's no picture: "Alex Kim" → "AK". */
function initials(name: string): string {
  const parts = name.trim().split(/\s+/u).filter(Boolean)
  const first = (s: string | undefined) => (s ? (Array.from(s)[0] ?? '').toLocaleUpperCase() : '')
  return (first(parts[0]) + (parts.length > 1 ? first(parts[parts.length - 1]) : '')) || '?'
}

const people = computed(() =>
  (props.card.entities ?? []).map((id) => {
    const e = hass.entities[id]
    if (!e) return { id, name: id, where: 'unknown' as Where, place: t('pc.unknown'), since: null, picture: undefined, initials: '?', missing: true }
    const name = entityName(e)
    const s = e.state
    let where: Where = 'zone'
    let place: string
    if (s === 'home') [where, place] = ['home', t('ac.home')]
    else if (s === 'not_home') [where, place] = ['away', t('ac.away')]
    else if (!s || s === 'unknown' || s === 'unavailable') [where, place] = ['unknown', t('pc.unknown')]
    else {
      const zone = hass.entities[`zone.${s}`]?.attributes.friendly_name
      place = t('ac.at', { zone: typeof zone === 'string' ? zone : s })
    }
    const since = where !== 'unknown' && e.last_changed ? relativeTime(e.last_changed, now.value) : null
    return { id, name, where, place, since, picture: homePath(e.attributes.entity_picture), initials: initials(name), missing: false }
  }),
)
const home = computed(() => people.value.filter((p) => p.where === 'home').length)
// More-info shows a person's history; a share link's viewer isn't signed in, so it stays closed.
const canOpen = computed(() => hass.mode !== 'share')
</script>

<template>
  <div class="dcard people">
    <div class="head">
      <span v-if="card.title" class="dcard-title">{{ card.title }}</span>
      <span class="count">{{ t('pc.home_n', { count: home }) }}</span>
    </div>
    <ul>
      <li v-for="p in people" :key="p.id">
        <component
          :is="canOpen && !p.missing ? 'button' : 'div'"
          :type="canOpen && !p.missing ? 'button' : undefined"
          class="who"
          :class="[p.where, { missing: p.missing }]"
          @click="canOpen && !p.missing && ui.openEntity(p.id)"
        >
          <span class="face" aria-hidden="true">
            <img v-if="p.picture" :src="p.picture" alt="" loading="lazy" referrerpolicy="no-referrer" />
            <span v-else>{{ p.initials }}</span>
          </span>
          <span class="nm">{{ p.name }}</span>
          <span class="st">{{ p.place }}</span>
          <span v-if="p.since" class="ago">{{ p.since }}</span>
        </component>
      </li>
    </ul>
  </div>
</template>

<style src="./card.css"></style>
<style scoped>
.head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}
.count {
  font-size: var(--t-xs);
  color: var(--ink-muted);
}
.dcard-title + .count {
  margin-inline-start: auto;
}
ul {
  list-style: none;
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(92px, 1fr));
  gap: 4px;
  flex: 1;
  align-content: center;
}
.who {
  display: grid;
  justify-items: center;
  gap: 4px;
  width: 100%;
  padding: 8px 4px;
  border-radius: var(--radius-s, 8px);
  text-align: center;
  transition: background-color 140ms;
}
button.who:hover {
  background: var(--surface-2);
}
.face {
  position: relative;
  display: grid;
  place-items: center;
  width: 44px;
  height: 44px;
  border-radius: 50%;
  background: var(--surface-2);
  color: var(--ink-muted);
  font-weight: var(--weight-strong);
  font-size: var(--t-s);
  /* Away: faded, with a dashed ring; home: a solid ring in the accent. */
  outline: 2px dashed var(--ink-faint);
  outline-offset: 2px;
  opacity: 0.6;
  transition: opacity 200ms, outline-color 200ms;
}
.face img {
  width: 100%;
  height: 100%;
  border-radius: 50%;
  object-fit: cover;
}
.home .face {
  outline: 2px solid var(--accent);
  color: var(--ink);
  opacity: 1;
}
.zone .face {
  outline-style: solid;
  opacity: 0.85;
}
.missing {
  opacity: 0.55;
}
.nm {
  font-size: var(--t-xs);
  font-weight: var(--weight-strong);
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.st {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.home .st {
  color: var(--ink);
}
.ago {
  font-size: var(--t-xs);
  color: var(--ink-muted);
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  margin-top: -3px;
}
@media (prefers-reduced-motion: reduce) {
  .who,
  .face {
    transition: none;
  }
}
</style>
