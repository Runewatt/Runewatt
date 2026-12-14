<script setup lang="ts">
import { computed,onMounted,onBeforeUnmount,ref,watch } from 'vue'
import type { Artwork } from './gallery-client'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'
const props=defineProps<{photos:Artwork[];previews:Record<string,string>;failed:Set<string>;current:string;busy:boolean;showing?:string}>()
const emit=defineEmits<{show:[photo:Artwork];visible:[ids:string[]]}>()
const root=ref<HTMLElement>(),width=ref(900),height=ref(600),top=ref(0)
const columns=computed(()=>Math.max(1,Math.floor((width.value+20)/300))),rowHeight=320
const count=computed(()=>Math.ceil(props.photos.length/columns.value))
const start=computed(()=>Math.max(0,Math.floor(top.value/rowHeight)-1)*columns.value)
const end=computed(()=>Math.min(props.photos.length,(Math.ceil((top.value+height.value)/rowHeight)+1)*columns.value))
const shown=computed(()=>props.photos.slice(start.value,end.value))
watch(shown,items=>emit('visible',items.map(p=>p.content_id)),{immediate:true})
watch(()=>props.photos,()=>{top.value=0;if(root.value)root.value.scrollTop=0})
let resize:ResizeObserver|undefined
onMounted(()=>{resize=new ResizeObserver(()=>{width.value=root.value!.clientWidth;height.value=root.value!.clientHeight});resize.observe(root.value!)})
onBeforeUnmount(()=>resize?.disconnect())
</script>
<template><div ref="root" class="gallery-scroll" :style="{height:`min(65vh, ${Math.max(1,count)*rowHeight}px)`}" @scroll="top=($event.target as HTMLElement).scrollTop"><div class="extent" :style="{height:`${count*rowHeight}px`}"><article v-for="(photo,index) in shown" :key="photo.content_id" class="photo" :class="{selected:current===photo.content_id}" :style="{top:`${Math.floor((start+index)/columns)*rowHeight}px`,left:`calc(${(start+index)%columns*100/columns}% + 4px)`,width:`calc(${100/columns}% - 20px)`}"><div class="preview"><img v-if="previews[photo.content_id]" :src="previews[photo.content_id]" :alt="t('fg.photo_alt',{id:photo.content_id})"/><span v-else>{{failed.has(photo.content_id)?t('fg.preview_failed'):t('fg.preview_loading')}}</span></div><div class="caption"><div><strong>{{photo.content_id}}</strong><small>{{current===photo.content_id?t('fg.selected_on_tv'):photo.image_date}}</small></div><button class="btn" v-busy="showing===photo.content_id" :aria-label="t('fg.show_on_tv',{id:photo.content_id})" @click="!busy && emit('show',photo)">{{t('fg.show')}}</button></div></article></div></div></template>
<style scoped>.gallery-scroll{overflow:auto;min-height:1px}.extent{position:relative}.photo{position:absolute;height:300px;overflow:hidden;border:1px solid var(--line);border-radius:var(--radius-l);background:var(--surface)}.photo.selected{box-shadow:inset 0 0 0 2px var(--selection)}.preview{height:200px;padding:12px;display:grid;place-items:center;background:var(--bg)}.preview img{width:100%;height:100%;object-fit:contain}.caption{padding:12px;display:flex;gap:8px;justify-content:space-between;align-items:center}.caption>div{min-width:0}.caption strong{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.caption small{display:block;color:var(--ink-muted);overflow:hidden;text-overflow:ellipsis;white-space:nowrap}</style>
