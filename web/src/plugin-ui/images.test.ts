import {describe,it,expect} from 'vitest'
import {checkImage,dimensions} from './images'
const png=(w:number,h:number)=>{const b=new Uint8Array(24);b.set([137,80,78,71]);const v=new DataView(b.buffer);v.setUint32(16,w);v.setUint32(20,h);return b}
describe('raster resource bounds',()=>{
 it('rejects huge dimensions before decoding',()=>{expect(()=>checkImage(png(100000,100000),1024)).toThrow();expect(()=>checkImage(png(0,10),1024)).toThrow()})
 it('rejects non-raster and oversized bytes',()=>{expect(()=>checkImage(new TextEncoder().encode('<svg onload="attack()"/>'),1024)).toThrow();expect(()=>checkImage(png(10,10),12)).toThrow()})
 it('reads bounded dimensions',()=>{expect(dimensions(png(512,256))).toEqual([512,256]);expect(()=>checkImage(png(512,256),1024)).not.toThrow()})
})
