/// <reference types="vite/client" />
interface ImportMetaEnv {
  /** "1" in the demo site build: open the demo house, with no way to sign in to a server. */
  readonly VITE_DEMO_SITE?: string
}
import 'vue-router'
declare module 'vue-router' {
  interface RouteMeta {
    title?: string
  }
}
