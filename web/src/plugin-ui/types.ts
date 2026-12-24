import type { PluginPage, UiComponent } from '@/generated/plugin-replies'

export type { PluginPage, UiComponent }
export interface PageBundle { page: PluginPage }
export const pageKey = (p: PluginPage) => `${p.plugin_id}/${p.id}/${p.entity_id ?? ''}`
export const pageLocation = (p: Pick<PluginPage, 'plugin_id' | 'id' | 'entity_id'>) => ({ name: 'plugin-page', params: { plugin: p.plugin_id, page: p.id }, query: p.entity_id ? { entity: p.entity_id } : {} })

export type GalleryComponent = Extract<UiComponent, { type: 'gallery' }>
export type SearchComponent = Extract<UiComponent, { type: 'search' }>
