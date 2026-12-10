import type { HassEntity } from '@/ha/types'

/** Home Assistant's media player feature bits (`supported_features`). */
export const MEDIA = {
  PAUSE: 1,
  SEEK: 2,
  VOLUME_SET: 4,
  VOLUME_MUTE: 8,
  PREVIOUS_TRACK: 16,
  NEXT_TRACK: 32,
  TURN_ON: 128,
  TURN_OFF: 256,
  PLAY_MEDIA: 512,
  VOLUME_STEP: 1024,
  SELECT_SOURCE: 2048,
  STOP: 4096,
  PLAY: 16384,
  SHUFFLE_SET: 32768,
  SELECT_SOUND_MODE: 65536,
  REPEAT_SET: 262144,
} as const

/** Whether the player says it can. One that reports no features at all (an old or simple
 * integration) is taken to have the basics: play, pause, skip and volume. */
export function mediaCan(e: HassEntity, bit: number): boolean {
  const f = e.attributes.supported_features
  if (f == null) return (bit & (MEDIA.PAUSE | MEDIA.PLAY | MEDIA.PREVIOUS_TRACK | MEDIA.NEXT_TRACK | MEDIA.VOLUME_SET)) !== 0
  return (Number(f) & bit) !== 0
}
