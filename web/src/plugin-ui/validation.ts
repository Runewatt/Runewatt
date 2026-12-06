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
  if(c.type==='gallery')return keys(c,['type','request','job','upload_begin','upload_chunk','pair'])&&['request','job','upload_begin','upload_chunk','pair'].every(k=>service(c[k]))
  return false
 })
}
