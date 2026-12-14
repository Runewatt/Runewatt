<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRouter } from 'vue-router'
import { useHass } from '@/stores/hass'
import { readerLanguage, t } from '@/i18n'
import type { PluginUi, UiEntity } from '../../../sdk/ui'
import { pageLocation, type PageBundle } from './types'
import { validPage } from './validation'
import Gallery from './Gallery.vue'
import ActionForm from './ActionForm.vue'
import PluginSearch from './PluginSearch.vue'
import { useBusy, vBusy } from '@/composables/busy'
const props = withDefaults(defineProps<{pluginId:string;pageId:string;entityId?:string|null;placement?:'page'|'entity'|'card'}>(), {placement:'page'})
const hass=useHass(), router=useRouter(), bundle=ref<PageBundle>(), error=ref(''), generation=ref(0)
let active=true, inflight=0, heartbeat:ReturnType<typeof setTimeout>|undefined
const why=(e:unknown)=>e instanceof Error?e.message:String(e)
const binding=()=>({plugin_id:props.pluginId,page_id:props.pageId,entity_id:props.entityId??null,placement:props.placement,digest:bundle.value?.page.digest,language:readerLanguage.value})
async function command(op:string,args:Record<string,unknown>={}) {
  if (!active || !hass.conn || hass.mode==='share') throw new Error(t('pu.sign_in'))
  const epoch=generation.value
  const result=await hass.conn.sendMessagePromise({type:`runewatt/plugin_ui/${op}`,...args,...binding()})
  if(!active || epoch!==generation.value) throw new Error(t('pu.closed'))
  return result
}
const api:PluginUi={
  get context(){return {pluginId:props.pluginId,pageId:props.pageId,entityId:props.entityId??null,placement:props.placement,demo:hass.mode==='demo'}},
  async entities(){return await command('entities') as UiEntity[]},
  async call<T>(service:string,data:Record<string,unknown>={}) {
    if(error.value || !bundle.value?.page.services.includes(service)) throw new Error(t('pu.unavailable'))
    if(inflight>=4) throw new Error(t('pu.busy'))
    if(new TextEncoder().encode(JSON.stringify(data)).length>48*1024) throw new Error(t('pu.too_large'))
    inflight++
    try {return await command('call',{service,data,confirmed:true}) as T} finally {inflight--}
  },
  async openPage(entityId?:string){
    if(!bundle.value) return
    if(entityId!==undefined && !/^[a-z_]+\.[a-z0-9_]+$/.test(entityId)) throw new Error(t('pu.unavailable'))
    await router.push(pageLocation({...bundle.value.page,entity_id:entityId??bundle.value.page.entity_id}))
  },
}
async function check(epoch:number){
  if(!active || epoch!==generation.value) return
  try {await command('entities');if(active && epoch===generation.value) heartbeat=setTimeout(()=>void check(epoch),5000)}
  catch(e){if(epoch===generation.value){error.value=why(e);bundle.value=undefined}}
}
async function load(){
  clearTimeout(heartbeat);const epoch=++generation.value;bundle.value=undefined;error.value=''
  try {const result=await command('open') as PageBundle;if(!validPage(result.page)) throw new Error(t('pu.invalid'));bundle.value=result;heartbeat=setTimeout(()=>void check(epoch),5000)}
  catch(e){if(epoch===generation.value) error.value=why(e)}
}
// A page's button shows its call on its way until the plugin answers; a press on it meanwhile does nothing.
const busy=useBusy()
async function button(index:number,service:string,data:Record<string,unknown>,label:string){
  if(busy.is(index) || !confirm(t('pu.confirm',{label,service}))) return
  await busy.run(index,async()=>{try{await api.call(service,data)}catch(e){error.value=why(e)}})
}
onMounted(()=>void load())
onBeforeUnmount(()=>{active=false;generation.value++;clearTimeout(heartbeat)})
watch(()=>[props.pluginId,props.pageId,props.entityId,props.placement,hass.conn,readerLanguage.value],()=>void load())
</script>
<template><section class="plugin-interface">
  <p v-if="error" role="alert">{{error}} <button class="btn" @click="load">{{t('pu.reload')}}</button></p>
  <template v-else-if="bundle">
    <p class="provider">{{t('pu.provided_by',{plugin:bundle.page.plugin_name})}}</p>
    <template v-for="(component,index) in bundle.page.components" :key="`${generation}:${index}`">
      <p v-if="component.type==='text'" class="text">{{component.text}}</p>
      <button v-else-if="component.type==='button'" class="btn" v-busy="busy.is(index)" @click="button(index,component.service,component.data,component.label)">{{component.label}}</button>
      <ActionForm v-else-if="component.type==='form'" :definition="component" :api="api" />
      <Gallery v-else-if="component.type==='gallery'" :definition="component" :api="api" />
      <PluginSearch v-else-if="component.type==='search'" :definition="component" :api="api" />
    </template>
  </template><p v-else role="status">{{t('pu.opening')}}</p>
</section></template>
<style scoped>.plugin-interface{width:100%;min-width:0;overflow:auto}.provider{padding:8px 16px;color:var(--ink-muted);font-size:var(--t-s)}.text{white-space:pre-wrap;overflow-wrap:anywhere;padding:16px}</style>
