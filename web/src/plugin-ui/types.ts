export interface PluginPage {
  plugin_id: string; plugin_name: string; digest: string; id: string; title: string; icon: string
  entity_id: string | null; placements: ('page' | 'entity' | 'card')[]; services: string[]; components: UiComponent[]
}
export interface PageBundle { page: PluginPage }
export const pageKey = (p: PluginPage) => `${p.plugin_id}/${p.id}/${p.entity_id ?? ''}`
export const pageLocation = (p: Pick<PluginPage, 'plugin_id' | 'id' | 'entity_id'>) => ({ name: 'plugin-page', params: { plugin: p.plugin_id, page: p.id }, query: p.entity_id ? { entity: p.entity_id } : {} })

export interface GalleryComponent {type:'gallery'; request:string; job:string; upload_begin:string; upload_chunk:string; pair:string}
export interface SearchComponent {type:'search'; label:string; service:string; actions:{label:string;service:string}[]}
export type UiComponent = {type:'text';text:string} | {type:'button';label:string;service:string;data:Record<string,unknown>} | {type:'form';label:string;service:string;fields:{name:string;label:string;kind:'text'|'number'|'boolean'}[]} | GalleryComponent | SearchComponent
