import { computed } from 'vue'
import type { IconName } from '@/components/icons'
import { useServerSettings } from '@/stores/settings'
import { t } from '@/i18n'

export interface SettingsPage {
  id: string
  to: string
  label: string
  blurb: string
  icon: IconName
  /** Its sections are searched; otherwise only its name and blurb are. */
  body?: 'appearance' | 'server' | 'connection' | 'about'
  /** The page draws its own heading and introduction, so the layout doesn't. */
  ownHead?: boolean
}

const ICONS: Record<string, IconName> = { home: 'home', network: 'grid', plugins: 'package', limits: 'gauge', server: 'cpu', homeassistant: 'link', backups: 'shield', radios: 'usb' }

/** Every Settings page, grouped. Shared by the Settings sidebar and the phone menu. */
export function useSettingsPages() {
  const store = useServerSettings()
  const groups = computed<{ title: string; pages: SettingsPage[] }[]>(() => [
    {
      title: t('settings.group.browser'),
      pages: [
        { id: 'appearance', to: '/settings', label: t('settings.page.appearance'), blurb: t('sp.appearance'), icon: 'palette', body: 'appearance' },
        { id: 'device', to: '/settings/device', label: t('settings.page.device'), blurb: t('sp.device'), icon: 'monitor' },
      ],
    },
    ...(store.supported === false || !store.view
      ? []
      : [
          {
            title: 'Runewatt',
            pages: [{ id: 'health', to: '/settings/health', label: t('settings.page.health'), blurb: t('hl.blurb'), icon: 'shield' as IconName }, { id: 'performance', to: '/settings/performance', label: t('settings.page.performance'), blurb: t('pf.blurb'), icon: 'gauge' as IconName }, { id: 'audit', to: '/settings/audit', label: t('settings.page.audit'), blurb: t('audit.blurb'), icon: 'clock' as IconName }, { id: 'logs', to: '/settings/logs', label: t('settings.page.logs'), blurb: t('logs.blurb'), icon: 'terminal' as IconName }, ...store.view.pages.map((p) => ({ id: p.id, to: `/settings/${p.id}`, label: p.label, blurb: p.blurb, icon: ICONS[p.id] ?? 'sliders', body: 'server' as const }))],
          },
        ]),
    {
      title: t('settings.group.home'),
      pages: [
        { id: 'areas', to: '/settings/areas', label: t('settings.page.areas'), blurb: t('sp.areas'), icon: 'home' },
        { id: 'zones', to: '/settings/zones', label: t('settings.page.zones'), blurb: t('zn.blurb'), icon: 'map' },
        { id: 'batteries', to: '/settings/batteries', label: t('settings.page.batteries'), blurb: t('sp.batteries'), icon: 'battery' },
        { id: 'helpers', to: '/settings/helpers', label: t('settings.page.helpers'), blurb: t('sp.helpers'), icon: 'sliders' },
        { id: 'voice', to: '/settings/voice', label: t('settings.page.voice'), blurb: t('sp.voice'), icon: 'speaker' },
        { id: 'code-cards', to: '/settings/code-cards', label: t('settings.page.code_cards'), blurb: t('sp.code_cards'), icon: 'code' },
        { id: 'eink', to: '/settings/eink', label: t('settings.page.eink'), blurb: t('sp.eink'), icon: 'image' },
      ],
    },
    {
      title: t('settings.group.access'),
      pages: [
        { id: 'accounts', to: '/settings/accounts', label: t('settings.page.accounts'), blurb: t('sp.accounts'), icon: 'people' },
        { id: 'tokens', to: '/settings/tokens', label: t('settings.page.tokens'), blurb: t('sp.tokens'), icon: 'key', ownHead: true },
        { id: 'developer', to: '/settings/developer', label: t('settings.page.developer'), blurb: t('sp.developer'), icon: 'code', ownHead: true },
        { id: 'connection', to: '/settings/connection', label: t('settings.page.connection'), blurb: t('sp.connection'), icon: 'cloud', body: 'connection' },
        { id: 'about', to: '/settings/about', label: t('settings.page.about'), blurb: t('sp.about'), icon: 'info', body: 'about' },
      ],
    },
  ])
  const pages = computed(() => groups.value.flatMap((g) => g.pages))
  return { groups, pages, refresh: () => store.refresh() }
}
