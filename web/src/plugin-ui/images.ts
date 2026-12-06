/** Bound raster dimensions before asking the browser to decode untrusted bytes. */
export function dimensions(b:Uint8Array):[number,number] {
 const v=new DataView(b.buffer,b.byteOffset,b.byteLength)
 if(b.length>=24&&b[0]===137&&b[1]===80&&b[2]===78&&b[3]===71)return [v.getUint32(16),v.getUint32(20)]
 if(b[0]===255&&b[1]===216){let i=2;while(i+9<b.length){if(b[i++]!==255)throw new Error('Invalid JPEG');while(b[i]===255)i++;const marker=b[i++]!;if(marker===217||marker===218)break;if(marker===1||(marker>=208&&marker<=215))continue;const len=v.getUint16(i);if(len<2||i+len>b.length)break;if([192,193,194,195,197,198,199,201,202,203,205,206,207].includes(marker))return [v.getUint16(i+5),v.getUint16(i+3)];i+=len}}
 if(b.length>=30&&String.fromCharCode(...b.slice(0,4))==='RIFF'&&String.fromCharCode(...b.slice(8,12))==='WEBP'){
 const kind=String.fromCharCode(...b.slice(12,16));if(kind==='VP8X')return [1+b[24]!+(b[25]!<<8)+(b[26]!<<16),1+b[27]!+(b[28]!<<8)+(b[29]!<<16)]
 if(kind==='VP8 ')return [v.getUint16(26,true)&16383,v.getUint16(28,true)&16383]
 if(kind==='VP8L'&&b[20]===47){const bits=v.getUint32(21,true);return [(bits&16383)+1,((bits>>>14)&16383)+1]}
 }
 throw new Error('Unsupported or malformed raster image')
}
export function checkImage(b:Uint8Array,maxBytes:number){
 if(b.length>maxBytes)throw new Error('Image too large')
 const [w,h]=dimensions(b);if(!w||!h||w>16384||h>16384||w*h>32000000)throw new Error('Image dimensions exceed the limit')
}
export async function previewUrl(bytes:Uint8Array,mime:string):Promise<string>{
 checkImage(bytes,2*1024*1024)
 const bitmap=await createImageBitmap(new Blob([bytes as BlobPart],{type:mime}))
 try {const scale=Math.min(1,512/Math.max(bitmap.width,bitmap.height)),canvas=document.createElement('canvas');canvas.width=Math.max(1,Math.round(bitmap.width*scale));canvas.height=Math.max(1,Math.round(bitmap.height*scale));const ctx=canvas.getContext('2d');if(!ctx)throw new Error('Preview unavailable');ctx.drawImage(bitmap,0,0,canvas.width,canvas.height);const blob=await new Promise<Blob|null>(r=>canvas.toBlob(r,'image/jpeg',0.8));if(!blob)throw new Error('Preview unavailable');return URL.createObjectURL(blob)}finally{bitmap.close()}
}
