import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { useHass } from './hass'
import { customSets, validateSet, type IconSet } from '@/icons/catalog'
import { loadJSON, saveJSON } from '@/utils/storage'

export const useIconSets = defineStore('icon-sets', () => {
  const hass = useHass()
  const error = ref('')
  const supported = ref(false)
  let epoch = 0
  let unsubscribe: (() => void) | undefined
  function accept(data: unknown) {
    if (!Array.isArray(data)) throw Error('Invalid icon-set response.')
    customSets.value = data.map(validateSet)
  }
  async function refresh() {
    const current = epoch
    if (hass.mode === 'demo') {
      accept(loadJSON<IconSet[]>('runewatt.demo.icons', []))
      supported.value = true
      return
    }
    if (!hass.conn || !hass.ready) return
    try {
      const result = await hass.conn.sendMessagePromise<IconSet[]>({ type: 'runewatt/icons/list' })
      if (current !== epoch) return
      accept(result)
      supported.value = true
      error.value = ''
    } catch {
      if (current === epoch) { supported.value = false; error.value = 'Shared icon sets are unavailable on this server.' }
    }
  }
  watch(() => [hass.conn, hass.ready, hass.mode], async () => {
    const current = ++epoch
    unsubscribe?.(); unsubscribe = undefined
    customSets.value = []; supported.value = false
    if (!hass.ready) return
    if (hass.mode !== 'demo' && hass.conn) {
      try {
        const stop = await hass.conn.subscribeMessage(() => { void refresh() }, { type: 'runewatt/icons/subscribe' })
        if (current !== epoch) { stop(); return }
        unsubscribe = stop
      } catch { /* Older servers can still display the bundled sets. */ }
    }
    if (current === epoch) await refresh()
  }, { immediate: true })
  async function upload(value: unknown) {
    const set = validateSet(value)
    if (customSets.value.some(s => s.namespace === set.namespace)) throw Error('That namespace is already in use.')
    if (hass.mode === 'demo') {
      const next = [...customSets.value, set]
      if (next.length > 20 || JSON.stringify(next).length > 2_000_000) throw Error('Icon sets are limited to 20 sets and 2 MB total.')
      saveJSON('runewatt.demo.icons', next)
      customSets.value = next
    } else {
      if (!hass.conn) throw Error('Connect to the server first.')
      const current = epoch
      const result = await hass.conn.sendMessagePromise({ type: 'runewatt/icons/save', set })
      if (current === epoch) accept(result)
    }
    return set.namespace
  }
  return { refresh, upload, supported, error }
})
