import './share/capture'
import { createApp } from 'vue'
import { createPinia } from 'pinia'
import './styles/fonts.css'
import './styles/base.css'
import './styles/tiles.css'
import './styles/extras.css'
import './styles/forced-colors.css'
import App from './App.vue'
import { router } from './router'
import { startApp } from './pwa'
import { startStaleReload } from './staleFiles'
import { startWakeLock } from './wakeLock'
import { startI18n } from './i18n'

startI18n()
startStaleReload(router)
createApp(App).use(createPinia()).use(router).mount('#app')
void startApp()
void startWakeLock()
