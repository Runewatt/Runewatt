// Security-critical UI always renders in the *app* theme, never a dashboard theme: consent
// sheets, the token reveal, login, and confirmations for sensitive actions (unlock, disarm…).
// Sheets are teleported to <body>, outside any dashboard scope, and additionally pin the app
// theme's variables on their own root, so even a sheet opened from inside a themed dashboard
// can't be restyled into "Deny looks like Allow".
import { computed } from 'vue'
import { useThemeStore } from '@/stores/theme'
import { themeVars } from './apply'

export function useAppThemeVars() {
  const t = useThemeStore()
  return computed<Record<string, string>>(() => ({ ...themeVars(t.active, t.accent), 'color-scheme': t.active.scheme }))
}
