import {useEffect} from 'react'
import {invoke} from '@tauri-apps/api/core'
import {listen} from '@tauri-apps/api/event'
import {campusNoticeBatch} from './campusNoticeGrouping'
export type CampusPetNotice={id:string;kind:'new_assignment'|'due_soon'|'files_ready';title:string;taskId?:string|null;courseId?:string|null;paths:string[]}
/** Pending notices are owned/persisted by canvas_sync. Never ack before a real display. */
export function usePetCampusReminders(){useEffect(()=>{
 let disposed=false,busy=false
 const consume=async()=>{if(disposed||busy)return;busy=true;try{
  const notices=await invoke<CampusPetNotice[]>('canvas_sync_request',{request:{type:'notices'}});if(disposed||!notices.length)return
  const batch=campusNoticeBatch(notices),paths=[...new Set(batch.flatMap(n=>n.paths??[]))].slice(0,20),id=batch.map(n=>n.id).join('|').slice(0,240)
  const displayed=await invoke<boolean>('pet_show_campus_notice',{id,title:batch.map(n=>n.title).join('；').slice(0,400),paths,taskId:batch.find(n=>n.taskId)?.taskId??null})
  if(displayed)await invoke('canvas_sync_request',{request:{type:'ack',ids:batch.map(n=>n.id)}})
 }catch{/* Unregistered sync or quiet/suspended companion retains durable pending items. */}finally{busy=false}}
 const stop=listen('canvas-sync-changed',()=>void consume());void consume();const timer=setInterval(()=>void consume(),60_000)
 return()=>{disposed=true;clearInterval(timer);void stop.then(fn=>fn())}
},[])}
