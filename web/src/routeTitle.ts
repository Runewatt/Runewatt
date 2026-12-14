import type { RouteMeta } from 'vue-router'
import { t, type Key } from '@/i18n'

/** Each route's title (`meta.title`, in English) in the app's language. */
export const ROUTE_TITLES: Record<string, Key> = {
  Home: 'nav.home',
  Dashboard: 'rt.dashboard',
  'Shared dashboard': 'rt.shared_dashboard',
  'Dashboard themes': 'te.title',
  Energy: 'nav.energy',
  History: 'nav.history',
  Logbook: 'nav.logbook',
  Entities: 'nav.entities',
  'Plugin page': 'plugin_ui.page',
  'Plugin pages': 'plugin_ui.pages',
  Automations: 'nav.automations',
  Automation: 'rt.automation',
  Scripts: 'nav.scripts',
  Script: 'rt.script',
  Scenes: 'nav.scenes',
  Scene: 'rt.scene',
  Shared: 'rt.shared',
  Tag: 'tag.label',
  Plugins: 'nav.plugins',
  Appearance: 'settings.page.appearance',
  'This device': 'settings.page.device',
  Accounts: 'settings.page.accounts',
  'Access tokens': 'settings.page.tokens',
  'API and MCP': 'settings.page.developer',
  Areas: 'settings.page.areas',
  Batteries: 'settings.page.batteries',
  'Code cards': 'settings.page.code_cards',
  'E-ink frames': 'settings.page.eink',
  Voice: 'settings.page.voice',
  Helpers: 'settings.page.helpers',
  Connection: 'settings.page.connection',
  About: 'settings.page.about',
  Performance: 'settings.page.performance',
  'Audit log': 'settings.page.audit',
  Logs: 'settings.page.logs',
  Health: 'settings.page.health',
  Zones: 'settings.page.zones',
  Settings: 'nav.settings',
}

/** A route's title in the app's language, or '' for a route without one. */
export function routeTitle(meta: RouteMeta): string {
  if (!meta.title) return ''
  const key = ROUTE_TITLES[meta.title]
  return key ? t(key) : meta.title
}
