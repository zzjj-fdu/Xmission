import {useEffect,useState} from 'react'
import {listen} from '@tauri-apps/api/event'
import {useCompanionStore} from '../store/companion'
/** Existing bag-open -> paper-in-paws -> bag-close animation, in all four atlases. */
export function usePetCourseworkFeedback(){
 const [fileName,setFileName]=useState('')
 useEffect(()=>{let disposed=false
  const stop=listen<{state:string;name:string}>('pet-coursework-feedback',({payload})=>{
   if(disposed||!payload)return
   const pet=useCompanionStore.getState()
   if(payload.state==='held'){setFileName(String(payload.name??'').slice(0,240));pet.act('remind',3_600_000)}
   else if(payload.state==='submitted'){setFileName('');pet.act('celebrate',1800)}
   else if(payload.state==='cancelled'||payload.state==='resolved'){setFileName('');if(pet.gesture==='remind'||pet.gesture==='bag-open')pet.act('bag-close',900)}
  });return()=>{disposed=true;void stop.then(fn=>fn())}
 },[])
 return fileName
}
