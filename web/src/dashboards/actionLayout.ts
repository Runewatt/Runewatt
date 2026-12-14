// How button-row cards draw their actions when a card doesn't pick: the dashboard's canvas
// provides its theme's choice (an app theme's `widgets.actions`; chips under a dashboard theme).
import { computed, inject, type ComputedRef, type InjectionKey } from 'vue'
import type { Theme } from '@/themes/schema'
import type { Card } from './types'
import type { ActionLayout } from './model'

export const ACTION_LAYOUT: InjectionKey<ComputedRef<ActionLayout>> = Symbol('action-layout')

/** The default a theme gives: an app theme's choice, or chips under a dashboard theme. */
export function themeActionLayout(appTheme: Pick<Theme, 'widgets'> | undefined, dashboardThemed: boolean): ActionLayout {
  return dashboardThemed ? 'chips' : (appTheme?.widgets?.actions ?? 'chips')
}

/** The layout a button-row card draws in: its own choice, else the theme's. */
export function useActionLayout(card: () => Card): ComputedRef<ActionLayout> {
  const theme = inject(ACTION_LAYOUT, computed<ActionLayout>(() => 'chips'))
  return computed(() => {
    const own = card().options?.layout
    return own === 'tiles' || own === 'chips' ? own : theme.value
  })
}
