import './share/capture'
import { createApp } from 'vue'
import { createPinia } from 'pinia'
import '@fontsource-variable/bricolage-grotesque/standard.css'
import '@fontsource/atkinson-hyperlegible/400.css'
import '@fontsource/atkinson-hyperlegible/700.css'
import './styles/base.css'
import './styles/tiles.css'
import App from './App.vue'
import { router } from './router'
import { startApp } from './pwa'
import { startWakeLock } from './wakeLock'
import { startI18n } from './i18n'

startI18n()
createApp(App).use(createPinia()).use(router).mount('#app')
void startApp()
void startWakeLock()
