import type { PluginPage, PageBundle } from './types'
import type { HassEntity } from '@/ha/types'
interface DemoDefinition {
  manifest: { id: string; name: string; ui_pages: PluginPage[] }
  seeds: {entity_id:string;state:string;area?:string;attributes:Record<string,unknown>}[]
  create: () => { call(service:string,data:Record<string,unknown>):Promise<unknown> }
}
// Only repository-owned demo adapters are compiled here, never installed plugin code.
const modules = import.meta.glob('../../../plugins/*/ui/demo.ts', {eager:true, import:'definition'}) as Record<string,DemoDefinition>
const definitions = Object.values(modules)
export const pluginDemoSeeds = definitions.flatMap(d => d.seeds)
export class PluginUiDemo {
  private instances = new Map(definitions.map(d => [d.manifest.id, d.create()]))
  constructor(private entities: () => HassEntity[]) {}
  async handle(msg: Record<string,unknown>) {
    const pages: PluginPage[] = definitions.flatMap(d => d.manifest.ui_pages.flatMap(p => d.seeds.map(e => ({...p, plugin_id:d.manifest.id, plugin_name:d.manifest.name, digest:'demo',entity_id:e.entity_id}))))
    if (msg.type === 'runewatt/plugin_ui/list') return pages
    const page = pages.find(p => p.plugin_id === msg.plugin_id && p.id === msg.page_id && p.entity_id === msg.entity_id)
    if (!page) throw new Error('Plugin interface unavailable')
    if (msg.type === 'runewatt/plugin_ui/open') return {page} satisfies PageBundle
    if (msg.type === 'runewatt/plugin_ui/entities') return this.entities().filter(e => e.entity_id === page.entity_id)
    if (msg.type === 'runewatt/plugin_ui/call' && page.services.includes(String(msg.service))) {
      return this.instances.get(page.plugin_id)!.call(String(msg.service).split('.')[1]!, (msg.data ?? {}) as Record<string,unknown>)
    }
    throw new Error('Plugin interface action is not permitted')
  }
}
