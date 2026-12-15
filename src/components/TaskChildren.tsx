import { useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import { activeTheme } from '../themes';

export function useDisclosure(key: string): [boolean, (open: boolean) => void] {
  const read = () => { try { return localStorage.getItem(key)!=='closed'; } catch { return true; } };
  const [open,setOpen] = useState(read);
  useEffect(()=>setOpen(read()),[key]);
  return [open, value=>{setOpen(value);try { localStorage.setItem(key,value?'open':'closed'); } catch { /* Storage may be disabled. */ }}];
}

export function TaskChildren({taskId,title,count,surface,focusKey,children,onChanged}: {
  taskId:string;title:string;count:number;surface:'main'|'widget';focusKey?:string;children:ReactNode;onChanged?:()=>void;
}) {
  const [open,setOpen]=useDisclosure(`xmission.children.${surface}.${taskId}`);
  useEffect(()=>{if(focusKey)setOpen(true);},[focusKey]);
  useEffect(()=>onChanged?.(),[open,onChanged]);
  if (!count) return null;
  return <div>
    <button type="button" aria-label={`${open?'收起':'展开'}${title}的子任务`} aria-expanded={open}
      onClick={()=>setOpen(!open)} style={{margin:'0 0 3px 32px',padding:'3px 5px',border:0,background:'transparent',color:activeTheme.colors.textMuted,fontFamily:activeTheme.font.body,fontSize:12,cursor:'pointer'}}>
      <span aria-hidden="true">{open?'▾':'▸'}</span> 子任务 {count}
    </button>
    {open&&children}
  </div>;
}
