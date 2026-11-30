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
  body?: 'appearance' | 'server' | 'connection'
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
        { id: 'appearance', to: '/settings', label: t('settings.page.appearance'), blurb: 'Light and dark themes, accent color, imported themes.', icon: 'palette', body: 'appearance' },
        { id: 'device', to: '/settings/device', label: t('settings.page.device'), blurb: 'Install Runewatt as an app on this phone, tablet or computer.', icon: 'monitor' },
      ],
    },
    ...(store.supported === false || !store.view
      ? []
      : [
          {
            title: 'Runewatt',
            pages: store.view.pages.map((p) => ({ id: p.id, to: `/settings/${p.id}`, label: p.label, blurb: p.blurb, icon: ICONS[p.id] ?? 'sliders', body: 'server' as const })),
          },
        ]),
    {
      title: t('settings.group.home'),
      pages: [
        { id: 'areas', to: '/settings/areas', label: t('settings.page.areas'), blurb: 'The rooms and places things are in, for dashboards and automations.', icon: 'home' },
        { id: 'helpers', to: '/settings/helpers', label: t('settings.page.helpers'), blurb: 'Toggles, numbers, dropdowns, counters and buttons of your own.', icon: 'sliders' },
        { id: 'voice', to: '/settings/voice', label: t('settings.page.voice'), blurb: 'The speech services Runewatt hears and speaks through, and trying them.', icon: 'speaker' },
        { id: 'code-cards', to: '/settings/code-cards', label: t('settings.page.code_cards'), blurb: 'Dashboard cards written in JavaScript, sandboxed. A preview.', icon: 'code' },
      ],
    },
    {
      title: t('settings.group.access'),
      pages: [
        { id: 'accounts', to: '/settings/accounts', label: t('settings.page.accounts'), blurb: 'Who can use the home, their passwords, and yours.', icon: 'people' },
        { id: 'tokens', to: '/settings/tokens', label: t('settings.page.tokens'), blurb: 'Create and revoke tokens for apps, scripts and agents.', icon: 'key', ownHead: true },
        { id: 'developer', to: '/settings/developer', label: t('settings.page.developer'), blurb: 'REST, WebSocket and MCP reference for building on Runewatt.', icon: 'code', ownHead: true },
        { id: 'connection', to: '/settings/connection', label: t('settings.page.connection'), blurb: 'Which server you are signed in to, its version, and sign out.', icon: 'cloud', body: 'connection' },
      ],
    },
  ])
  const pages = computed(() => groups.value.flatMap((g) => g.pages))
  return { groups, pages, refresh: () => store.refresh() }
}
