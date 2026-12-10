import { computed, ref, watch, type Ref } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { safePicture } from '@/camera/stream'

/** Pictures asked for, by entity and address: a data: URL, or null when there's none. */
const asked = new Map<string, Promise<string | null>>()
const KEEP = 40

/**
 * A media player's cover art, as something the page may load: a same-server path as is
 * (the demo, or Home Assistant's own proxy), otherwise the picture Runewatt fetched from the
 * address the player's plugin gave (`runewatt/media/art`). Null while there's none.
 */
export function useMediaArt(entity: Ref<HassEntity | undefined>) {
  const hass = useHass()
  const src = ref<string | null>(null)
  const raw = computed(() => {
    const a = entity.value?.attributes
    const p = a?.entity_picture ?? a?.media_image_url
    return typeof p === 'string' && p ? p : null
  })
  watch(
    [raw, () => hass.conn],
    async ([p]) => {
      if (!p) {
        src.value = null
        return
      }
      const direct = safePicture(p, hass.httpSession()?.baseUrl)
      const conn = hass.conn
      const id = entity.value?.entity_id
      if (direct || !/^https?:\/\//i.test(p) || !conn || !id) {
        src.value = direct
        return
      }
      const key = `${id}\n${p}`
      let answer = asked.get(key)
      if (!answer) {
        answer = conn
          .sendMessagePromise<{ url?: unknown }>({ type: 'runewatt/media/art', entity_id: id })
          .then((r) => (typeof r?.url === 'string' && safePicture(r.url) ? r.url : null))
          .catch(() => null)
          .then((u) => {
            // Not kept when there was none, so it's asked again later.
            if (!u) asked.delete(key)
            return u
          })
        asked.set(key, answer)
        if (asked.size > KEEP) asked.delete(asked.keys().next().value!)
      }
      const url = await answer
      if (raw.value === p) src.value = url
    },
    { immediate: true },
  )
  return src
}
