import {invoke} from '@tauri-apps/api/core'

export const COURSEWORK_CHUNK_BYTES=1024*1024
const phase='x-xmission-transfer-phase'
const transferId='x-xmission-transfer-id'
const empty=()=>new ArrayBuffer(0)

export async function stageCourseworkFile(file:File|undefined,onProgress?:(done:number,total:number)=>void){
 const name=file?new TextEncoder().encode(file.name):new Uint8Array()
 const id=await invoke<string>('pet_receive_coursework',empty(),{headers:{[phase]:'begin','x-xmission-filename':btoa(String.fromCharCode(...name)),'x-xmission-size':String(file?.size??0)}})
 if(!file)throw Error('请选择一个文件；多个材料请先压缩。')
 try{
  onProgress?.(0,file.size)
  for(let offset=0;offset<file.size;offset+=COURSEWORK_CHUNK_BYTES){
   const end=Math.min(offset+COURSEWORK_CHUNK_BYTES,file.size)
   const chunk=await file.slice(offset,end).arrayBuffer()
   await invoke('pet_receive_coursework',chunk,{headers:{[phase]:'append',[transferId]:id,'x-xmission-offset':String(offset)}})
   onProgress?.(end,file.size)
  }
  await invoke('pet_receive_coursework',empty(),{headers:{[phase]:'finish',[transferId]:id}})
 }catch(error){
  await invoke('pet_receive_coursework',empty(),{headers:{[phase]:'abort',[transferId]:id}}).catch(()=>{})
  throw error
 }
}
