import { onBeforeUnmount, ref } from 'vue'

/** The phone layout: the top app bar and hamburger drawer instead of the side rail. Keep in sync with the 760px breakpoints in CSS. */
export const PHONE_QUERY = '(max-width: 760px)'

/** True while the window is phone-sized; updates when it's resized or rotated. */
export function usePhone() {
  const mq = typeof window !== 'undefined' && window.matchMedia ? window.matchMedia(PHONE_QUERY) : null
  const phone = ref(mq?.matches ?? false)
  const update = (e: MediaQueryListEvent) => (phone.value = e.matches)
  mq?.addEventListener('change', update)
  onBeforeUnmount(() => mq?.removeEventListener('change', update))
  return phone
}
