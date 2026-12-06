import { nextTick } from 'vue'
import type { RouteLocationNormalized, Router } from 'vue-router'
import { announce } from '@/composables/announce'
import { routeTitle } from '@/routeTitle'

/**
 * Where a page change leaves keyboard focus, and what a screen reader says about it. Without this, opening a page
 * from the menu leaves focus on the link that's gone, and nothing says the page changed.
 *
 * Focus moves to the page (`#main`), or, between pages that share a layout (the settings pages), to the part that
 * changed (`[data-route-focus]`), so Tab carries on from the top of the new page. The page's heading is announced.
 * Changes that keep the page (only the query or hash) and the first page opened leave focus where it is.
 */
export function focusOnNavigate(router: Router) {
  router.afterEach(async (to, from, failure) => {
    if (failure || !from.matched.length || to.path === from.path) return
    await nextTick()
    const target = pageTarget(to, from)
    if (!target) return
    target.focus({ preventScroll: true })
    announce(pageName(target, to))
  })
}

function pageTarget(to: RouteLocationNormalized, from: RouteLocationNormalized): HTMLElement | null {
  const sameLayout = to.matched.length > 1 && from.matched[0]?.path === to.matched[0]?.path
  const inner = sameLayout ? document.querySelector<HTMLElement>('[data-route-focus]') : null
  return inner ?? document.getElementById('main')
}

/** What the page is called: its own label, else its main heading, else the route's title. */
export function pageName(target: HTMLElement, to: RouteLocationNormalized): string {
  const label = target.getAttribute('aria-label')?.trim()
  if (label) return label
  const heading = target.querySelector('h1')?.textContent?.replace(/\s+/g, ' ').trim()
  return heading || routeTitle(to.meta)
}
