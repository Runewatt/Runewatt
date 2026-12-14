import { watch } from 'vue'
import { createRouter, createWebHistory } from 'vue-router'
import { locale } from '@/i18n'
import { routeTitle } from '@/routeTitle'
import { focusOnNavigate } from '@/composables/routeFocus'

export const router = createRouter({
  history: createWebHistory(import.meta.env.BASE_URL),
  routes: [
    { path: '/', name: 'home', component: () => import('./views/DashboardView.vue'), meta: { title: 'Home', offline: true } },
    { path: '/d/:id', name: 'dashboard', component: () => import('./views/DashboardView.vue'), meta: { title: 'Dashboard', offline: true } },
    // A share link: its first dashboard at /share, any others it covers at /share/<id>.
    { path: '/share/:id?', name: 'share', component: () => import('./views/DashboardView.vue'), meta: { title: 'Shared dashboard' } },
    { path: '/dashboards/themes', name: 'dashboard-themes', component: () => import('./views/ThemeEditorView.vue'), meta: { title: 'Dashboard themes' } },
    { path: '/energy', name: 'energy', component: () => import('./views/EnergyView.vue'), meta: { title: 'Energy' } },
    { path: '/history', name: 'history', component: () => import('./views/HistoryView.vue'), meta: { title: 'History' } },
    { path: '/logbook', name: 'logbook', component: () => import('./views/LogbookView.vue'), meta: { title: 'Logbook' } },
    { path: '/entities', name: 'entities', component: () => import('./views/EntitiesView.vue'), meta: { title: 'Entities', offline: true } },
    { path: '/plugin-pages/:plugin/:page', name: 'plugin-page', component: () => import('./views/PluginPageView.vue'), meta: { title: 'Plugin page' } },
    { path: '/automations', name: 'automations', component: () => import('./views/AutomationsView.vue'), meta: { title: 'Automations' } },
    { path: '/automations/:id', name: 'automation', component: () => import('./views/AutomationEditorView.vue'), meta: { title: 'Automation' } },
    { path: '/scripts', name: 'scripts', component: () => import('./views/ScriptsView.vue'), meta: { title: 'Scripts' } },
    { path: '/scripts/:id', name: 'script', component: () => import('./views/ScriptEditorView.vue'), meta: { title: 'Script' } },
    { path: '/scenes', name: 'scenes', component: () => import('./views/ScenesView.vue'), meta: { title: 'Scenes' } },
    { path: '/scenes/:id', name: 'scene', component: () => import('./views/SceneEditorView.vue'), meta: { title: 'Scene' } },
    // What another app's share sheet sends the installed app (the manifest's share_target).
    { path: '/share-target', name: 'share-target', component: () => import('./views/ShareTargetView.vue'), meta: { title: 'Shared' } },
    // An NFC tag's page: the address a tag written in Settings › This device holds.
    { path: '/tag/:id', name: 'tag', component: () => import('./views/TagView.vue'), meta: { title: 'Tag' } },
    { path: '/plugins', name: 'plugins', component: () => import('./views/PluginsView.vue'), meta: { title: 'Plugins' } },
    { path: '/plugin-pages', name: 'plugin-pages', component: () => import('./views/PluginPagesView.vue'), meta: { title: 'Plugin pages' } },
    {
      path: '/settings',
      component: () => import('./views/settings/SettingsLayout.vue'),
      children: [
        { path: '', name: 'settings', component: () => import('./views/settings/AppearanceView.vue'), meta: { title: 'Appearance' } },
        { path: 'performance', name: 'performance', component: () => import('./views/settings/PerformanceView.vue'), meta: { title: 'Performance' } },
        { path: 'health', name: 'health', component: () => import('./views/settings/HealthView.vue'), meta: { title: 'Health' } },
        { path: 'logs', name: 'logs', component: () => import('./views/settings/LogsView.vue'), meta: { title: 'Logs' } },
        { path: 'audit', name: 'audit', component: () => import('./views/settings/AuditView.vue'), meta: { title: 'Audit log' } },
        { path: 'device', name: 'device', component: () => import('./views/settings/DeviceView.vue'), meta: { title: 'This device' } },
        { path: 'accounts', name: 'accounts', component: () => import('./views/settings/AccountsView.vue'), meta: { title: 'Accounts' } },
        { path: 'tokens', name: 'tokens', component: () => import('./views/settings/TokensView.vue'), meta: { title: 'Access tokens' } },
        { path: 'developer', name: 'developer', component: () => import('./views/settings/DeveloperView.vue'), meta: { title: 'API and MCP' } },
        { path: 'batteries', name: 'batteries', component: () => import('./views/settings/BatteriesView.vue'), meta: { title: 'Batteries' } },
        { path: 'areas', name: 'areas', component: () => import('./views/settings/AreasView.vue'), meta: { title: 'Areas' } },
        { path: 'zones', name: 'zones', component: () => import('./views/settings/ZonesView.vue'), meta: { title: 'Zones' } },
        { path: 'code-cards', name: 'code-cards', component: () => import('./views/settings/CodeCardsView.vue'), meta: { title: 'Code cards' } },
        { path: 'eink', name: 'eink', component: () => import('./views/settings/EinkView.vue'), meta: { title: 'E-ink frames' } },
        { path: 'voice', name: 'voice', component: () => import('./views/settings/VoiceView.vue'), meta: { title: 'Voice' } },
        { path: 'helpers', name: 'helpers', component: () => import('./views/settings/HelpersView.vue'), meta: { title: 'Helpers' } },
        { path: 'about', name: 'about', component: () => import('./views/settings/AboutView.vue'), meta: { title: 'About', offline: true } },
        { path: 'connection', name: 'connection', component: () => import('./views/settings/ConnectionView.vue'), meta: { title: 'Connection' } },
        // Server settings pages (home, network, plugins, limits, server, ...), declared by the server.
        { path: ':page', name: 'server-settings', component: () => import('./views/settings/ServerSettingsView.vue'), props: true, meta: { title: 'Settings' } },
      ],
    },
    { path: '/:pathMatch(.*)*', redirect: '/' },
  ],
  scrollBehavior: () => ({ top: 0 }),
})

function setDocumentTitle() {
  const title = routeTitle(router.currentRoute.value.meta)
  document.title = title ? `${title} · Runewatt` : 'Runewatt'
}
router.afterEach(setDocumentTitle)
focusOnNavigate(router)
watch(locale, setDocumentTitle)
