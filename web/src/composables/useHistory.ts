import { onMounted, ref, watch, type Ref } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'

/** Numeric history for a sensor: loads the last N hours, then appends live updates. */
export function useNumericHistory(entity: Ref<HassEntity | undefined>, hours = 24) {
  const hass = useHass()
  const points = ref<{ t: number; v: number }[]>([])
  const loaded = ref(false)

  async function load() {
    const e = entity.value
    if (!e) return
    const raw = await hass.fetchHistory(e.entity_id, hours)
    points.value = raw.map((p) => ({ t: p.t, v: Number(p.v) })).filter((p) => Number.isFinite(p.v))
    loaded.value = true
  }

  onMounted(load)
  watch(
    () => entity.value?.entity_id,
    () => load(),
  )
  watch(
    () => entity.value?.last_updated,
    () => {
      const e = entity.value
      if (!e || !loaded.value) return
      const v = Number(e.state)
      if (!Number.isFinite(v)) return
      const t = Date.parse(e.last_updated)
      const cutoff = Date.now() - hours * 3600_000
      points.value = [...points.value.filter((p) => p.t >= cutoff), { t, v }]
    },
  )
  return { points, loaded }
}
