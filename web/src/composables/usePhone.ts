import { onBeforeUnmount, ref } from 'vue'

/**
 * The phone layout: the top app bar and hamburger drawer instead of the side rail. A phone turned
 * sideways is wide but short, and gets it too: a touch screen no taller than 500px.
 * Keep in sync with the phone breakpoints in CSS, which spell this query out.
 */
export const PHONE_QUERY = '(max-width: 760px), (max-height: 500px) and (pointer: coarse)'

/** True while the window is phone-sized; updates when it's resized or rotated. */
export function usePhone() {
  const mq = typeof window !== 'undefined' && window.matchMedia ? window.matchMedia(PHONE_QUERY) : null
  const phone = ref(mq?.matches ?? false)
  const update = (e: MediaQueryListEvent) => (phone.value = e.matches)
  mq?.addEventListener('change', update)
  onBeforeUnmount(() => mq?.removeEventListener('change', update))
  return phone
}
