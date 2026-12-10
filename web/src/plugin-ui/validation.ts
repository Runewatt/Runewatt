import type { PluginPage } from './types'
const object=(x:unknown):x is Record<string,unknown>=>!!x&&typeof x==='object'&&!Array.isArray(x)
const text=(x:unknown,max:number)=>typeof x==='string'&&x.length<=max
const keys=(x:Record<string,unknown>,allowed:string[])=>Object.keys(x).every(k=>allowed.includes(k))
const safeKey=(x:unknown)=>typeof x==='string'&&/^[a-z0-9_-]{1,64}$/.test(x)&&!['__proto__','constructor','prototype','entity_id','area_id','device_id','floor_id','label_id'].includes(x)
export function validPage(x:unknown):x is PluginPage {
 if(!object(x)||!Array.isArray(x.services)||x.services.length>64||!x.services.every(s=>typeof s==='string'&&/^[a-z0-9_-]+\.[a-z0-9_-]+$/.test(s))||!Array.isArray(x.components)||!x.components.length||x.components.length>32) return false
 if(x.components.filter(c=>object(c)&&c.type==='gallery').length>1)return false
 if(['html','script','style','url'].some(k=>k in x)||new TextEncoder().encode(JSON.stringify(x.components)).length>65536)return false
 const service=(s:unknown)=>typeof s==='string'&&(x.services as unknown[]).includes(s)
 return x.components.every(c=>{
  if(!object(c))return false
  if(c.type==='text')return keys(c,['type','text'])&&text(c.text,4096)
  if(c.type==='button')return keys(c,['type','label','service','data'])&&text(c.label,160)&&service(c.service)&&object(c.data)&&Object.keys(c.data).length<=16&&Object.entries(c.data).every(([k,v])=>safeKey(k)&&(typeof v==='boolean'||typeof v==='number'||text(v,1024)))
  if(c.type==='form')return keys(c,['type','label','service','fields'])&&text(c.label,160)&&service(c.service)&&Array.isArray(c.fields)&&c.fields.length>0&&c.fields.length<=16&&new Set(c.fields.map(f=>object(f)?f.name:null)).size===c.fields.length&&c.fields.every(f=>object(f)&&keys(f,['name','label','kind'])&&safeKey(f.name)&&text(f.label,160)&&['text','number','boolean'].includes(String(f.kind)))
  if(c.type==='search')return keys(c,['type','label','service','actions'])&&text(c.label,160)&&service(c.service)&&Array.isArray(c.actions)&&c.actions.length<=4&&c.actions.every(a=>object(a)&&keys(a,['label','service'])&&text(a.label,40)&&service(a.service))
  if(c.type==='gallery')return keys(c,['type','request','job','upload_begin','upload_chunk','pair'])&&['request','job','upload_begin','upload_chunk','pair'].every(k=>service(c[k]))
  return false
 })
}
/** A plugin's answer to an action, as one line of plain text: a short string, or up to three of an object's
 * text, number or yes/no fields ("Sent: cool 24°"). Anything else, or nothing, is ''. */
export function replySummary(x:unknown):string {
 const short=(v:unknown)=>typeof v==='string'?v.trim().slice(0,160):typeof v==='number'&&Number.isFinite(v)?String(v):typeof v==='boolean'?(v?'yes':'no'):''
 if(!object(x))return short(x)
 const parts=Object.entries(x).filter(([k])=>safeKey(k)).map(([k,v]):[string,string]=>[k,short(v)]).filter(([,v])=>v).slice(0,3)
 return parts.map(([k,v])=>`${k.charAt(0).toUpperCase()}${k.slice(1).replace(/[_-]/g,' ')}: ${v}`).join(' · ')
}
export interface SearchItem {id:string;title:string;subtitle?:string;detail?:string}
/** A search service's answer, if it's the shape the search box shows: at most 100 plain-text results. */
export function searchItems(x:unknown):SearchItem[]|null {
 if(!object(x)||!Array.isArray(x.items)||x.items.length>100)return null
 const ok=x.items.every(i=>object(i)&&text(i.id,256)&&!!i.id&&text(i.title,160)&&(i.subtitle===undefined||text(i.subtitle,160))&&(i.detail===undefined||text(i.detail,1024)))
 return ok?(x.items as SearchItem[]).map(({id,title,subtitle,detail})=>({id,title,subtitle,detail})):null
}
