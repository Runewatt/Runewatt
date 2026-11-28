// Shared inputs for card and section visibility conditions: entity states, the screen size
// class and the local minute. One window listener and one timer for the whole page.

import { computed, ref } from 'vue'
import { useHass } from '@/stores/hass'
import { screenOf, type ConditionContext } from './model'

const width = ref(typeof window === 'undefined' ? 1280 : window.innerWidth)
const minute = ref(0)
let started = false

function nowMinute() {
  const d = new Date()
  return d.getHours() * 60 + d.getMinutes()
}

function start() {
  if (started || typeof window === 'undefined') return
  started = true
  minute.value = nowMinute()
  window.addEventListener('resize', () => (width.value = window.innerWidth), { passive: true })
  setInterval(() => (minute.value = nowMinute()), 30_000)
}

export function useConditionContext() {
  start()
  const hass = useHass()
  return computed<ConditionContext>(() => ({ entities: hass.entities, screen: screenOf(width.value), minute: minute.value }))
}
