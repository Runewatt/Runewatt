import {describe,it,expect} from 'vitest'
import {validPage} from './validation'
import manifest from '../../../plugins/samsung-tv/pkg/runewatt-plugin.json'
const page=()=>JSON.parse(JSON.stringify(manifest.ui_pages[0]))
describe('declarative interface boundary',()=>{
 it('accepts the signed gallery definition',()=>expect(validPage(page())).toBe(true))
 it('rejects executable fields and resource loaders',()=>{
  for(const key of ['script','html','style','url'])expect(validPage({...page(),[key]:'attack'})).toBe(false)
  for(const type of ['iframe','html','script','image','video','worker'])expect(validPage({...page(),components:[{type,url:'https://example.com'}]})).toBe(false)
  expect(validPage({...page(),components:[{type:'text',text:'hello',onload:'attack'}]})).toBe(false)
 })
 it('treats markup as ordinary text and rejects nested layouts',()=>{
  expect(validPage({...page(),components:[{type:'text',text:'<img src=x onerror=attack()>'}]})).toBe(true)
  expect(validPage({...page(),components:[{type:'text',text:'safe',children:[{type:'script'}]}]})).toBe(false)
 })
 it('bounds definitions and forbids foreign actions and target injection',()=>{
  expect(validPage({...page(),components:Array(33).fill({type:'text',text:'x'})})).toBe(false)
  expect(validPage({...page(),components:[{type:'button',label:'Go',service:'system.restart',data:{}}]})).toBe(false)
  expect(validPage({...page(),components:[{type:'button',label:'Go',service:'samsung_tv.pair',data:{entity_id:'light.other'}}]})).toBe(false)
  expect(validPage({...page(),components:[{type:'form',label:'Go',service:'samsung_tv.pair',fields:[{name:'__proto__',label:'x',kind:'text'}]}]})).toBe(false)
 })
})
