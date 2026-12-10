import {describe,it,expect} from 'vitest'
import {replySummary,searchItems,validPage} from './validation'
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
 it('accepts a search box with its own actions, and bounds its answers',()=>{
  const search={type:'search',label:'Find a remote',service:'samsung_tv.pair',actions:[{label:'Add',service:'samsung_tv.pair'}]}
  expect(validPage({...page(),components:[search]})).toBe(true)
  expect(validPage({...page(),components:[{...search,actions:[{label:'Go',service:'system.restart'}]}]})).toBe(false)
  expect(validPage({...page(),components:[{...search,actions:Array(5).fill(search.actions[0])}]})).toBe(false)
  expect(validPage({...page(),components:[{...search,url:'https://example.com'}]})).toBe(false)
  expect(searchItems({items:[{id:'a',title:'A',subtitle:'B',extra:'dropped'}]})).toEqual([{id:'a',title:'A',subtitle:'B',detail:undefined}])
  expect(searchItems({items:[{id:'',title:'A'}]})).toBeNull()
  expect(searchItems({items:[{id:'a',title:{html:'x'}}]})).toBeNull()
  expect(searchItems({items:Array(101).fill({id:'a',title:'A'})})).toBeNull()
  expect(searchItems([])).toBeNull()
 })
 it('sums up what an action answered in one line of plain text',()=>{
  expect(replySummary({sent:'cool 24°'})).toBe('Sent: cool 24°')
  expect(replySummary({entity_id:'climate.x',ok:true,count:2,nested:{a:1}})).toBe('Ok: yes · Count: 2')
  expect(replySummary({a:'1',b:'2',c:'3',d:'4'})).toBe('A: 1 · B: 2 · C: 3')
  expect(replySummary(' learned ')).toBe('learned')
  expect(replySummary('x'.repeat(500))).toHaveLength(160)
  expect(replySummary(null)).toBe('')
  expect(replySummary([1,2])).toBe('')
  expect(replySummary(JSON.parse('{"__proto__":"x","items":[]}'))).toBe('')
 })
 it('bounds definitions and forbids foreign actions and target injection',()=>{
  expect(validPage({...page(),components:Array(33).fill({type:'text',text:'x'})})).toBe(false)
  expect(validPage({...page(),components:[{type:'button',label:'Go',service:'system.restart',data:{}}]})).toBe(false)
  expect(validPage({...page(),components:[{type:'button',label:'Go',service:'samsung_tv.pair',data:{entity_id:'light.other'}}]})).toBe(false)
  expect(validPage({...page(),components:[{type:'form',label:'Go',service:'samsung_tv.pair',fields:[{name:'__proto__',label:'x',kind:'text'}]}]})).toBe(false)
 })
})
