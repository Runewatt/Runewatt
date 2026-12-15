<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import type { HassEntity } from '@/ha/types'
import { useHass } from '@/stores/hass'
import { entityName } from '@/utils/entity'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'
const props = defineProps<{ entity: HassEntity }>()
const hass = useHass(), picture = ref(''), busy = ref(false), problem = ref('')
const ready = computed(() => !!hass.conn && !hass.stale && props.entity.state !== 'unavailable' && !!props.entity.attributes.has_image)
let generation = 0, timer: ReturnType<typeof setTimeout> | undefined, last = 0, stopped = false
function changed() {
  generation++; picture.value = ''; problem.value = ''
  if (timer) clearTimeout(timer)
  timer = undefined
  if (ready.value && !busy.value) schedule()
}
function schedule() {
  timer = setTimeout(() => { timer = undefined; void read() }, Math.max(0, last + 1000 - Date.now()))
}
async function read() {
  if (!ready.value || busy.value || stopped) return
  if (timer) clearTimeout(timer)
  timer = undefined
  const current = generation, entityId = props.entity.entity_id
  busy.value = true; problem.value = ''; last = Date.now()
  try {
    const result = await hass.conn!.sendMessagePromise<{ url: string }>({ type: 'runewatt/image/read', entity_id: entityId })
    if (current !== generation || stopped) return
    if (typeof result.url !== 'string' || result.url.length > 3 * 1024 * 1024 || !/^data:image\/(png|jpeg|webp|gif);base64,[A-Za-z0-9+/]+={0,2}$/.test(result.url)) throw new Error('invalid image')
    picture.value = result.url
  } catch (error) {
    if (current === generation && !stopped) problem.value = (error as { code?: string })?.code === 'unauthorized' ? t('image.host_permission') : t('image.failed')
  } finally {
    busy.value = false
    if (current !== generation && ready.value && !stopped) schedule()
  }
}
watch([() => props.entity.entity_id, () => props.entity.state, () => props.entity.attributes.image_revision, () => ready.value], changed, { immediate: true })
onBeforeUnmount(() => { stopped = true; generation++; if (timer) clearTimeout(timer) })
</script>
<template>
  <section class="image-viewer" :aria-label="t('image.picture')" :aria-busy="busy">
    <img v-if="picture" :src="picture" :alt="entityName(entity)" @error="picture = ''; problem = t('image.failed')" />
    <p v-else-if="busy">{{ t('image.loading') }}</p>
    <p v-else-if="!ready">{{ t('image.waiting') }}</p>
    <p v-if="problem" role="alert">{{ problem }}</p>
    <p v-else-if="entity.attributes.image_error" role="alert">{{ entity.attributes.image_error }}</p>
    <button v-busy="busy" class="btn" type="button" :disabled="!ready" @click.stop="read">{{ t('image.refresh') }}</button>
  </section>
</template>
<style scoped>
.image-viewer { display: grid; min-width: 0; gap: 8px; overflow-wrap: anywhere; }
img { display: block; width: 100%; max-height: 65vh; object-fit: contain; }
p { margin: 0; color: var(--ink-muted); } button { justify-self: start; }
</style>
