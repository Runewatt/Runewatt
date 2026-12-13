import { officialPluginId } from '@/plugins/identity'
import { t } from '@/i18n'
import { cap } from '@/utils/entity'

/** A registry platform as people know it: the plugin's name, or Runewatt, Home Assistant or MQTT. */
export function sourceName(platform: string | null | undefined, installed: readonly { id: string; name: string }[]): string {
  if (platform === 'runewatt') return t('pu.src_builtin')
  if (platform === 'ha_bridge') return 'Home Assistant'
  if (!platform) return t('pu.src_unknown')
  if (officialPluginId(platform) === 'runewatt.mqtt') return 'MQTT'
  return installed.find((p) => officialPluginId(p.id) === officialPluginId(platform))?.name ?? cap(platform.replace(/_/g, ' '))
}
