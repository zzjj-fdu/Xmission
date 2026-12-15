import {useEffect} from 'react'
import {invoke} from '@tauri-apps/api/core'
import {listen} from '@tauri-apps/api/event'
/** Mounted in the actual original main WebView. No school credential crosses to the pet. */
export function usePetCourseworkBridge(){useEffect(()=>{
 let disposed=false;const seen=new Set<string>();
 const stop=listen<{id:string}>('pet-coursework-rpc',async({payload})=>{
  if(disposed||typeof payload?.id!=='string'||seen.has(payload.id))return;seen.add(payload.id)
  let request:unknown
  try{request=await invoke('pet_coursework_take',{id:payload.id})}catch{seen.delete(payload.id);return}
  if(disposed)return
  let result:unknown,error:string|undefined
  try{result=await invoke('original_fudan_request',{request})}catch(e){error=String(e)}
  if(!disposed)await invoke('pet_coursework_reply',{id:payload.id,result:result??null,error:error??null}).catch(()=>{})
  seen.delete(payload.id)
 });return()=>{disposed=true;void stop.then(fn=>fn())}
},[])}
