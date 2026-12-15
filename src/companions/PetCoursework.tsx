import {useCallback,useEffect,useRef,useState} from 'react'
import {invoke} from '@tauri-apps/api/core'
import {listen} from '@tauri-apps/api/event'
import {useFox} from './useFox'
import {suggestCoursework,type CourseworkCandidate} from './courseworkMatching'
import {stageCourseworkFile} from './stageCourseworkFile'
import './pet-menu.css'
import './pet-coursework.css'

type Receipt={workflow_state?:string;attempt?:number}
type FileInfo={id:string;name:string;size:number;note?:string;state:'preview'|'sending'|'submitted'|'unknown'|'resolved';course?:number;assignment?:number;receipt?:Receipt}
const request=<T,>(action:string,extra:Record<string,unknown>={})=>invoke<T>('pet_coursework_request',{action,...extra})
const dateLabel=(date?:string|null)=>{
 if(!date)return '';const value=new Date(date.replace(' ','T'));return Number.isNaN(value.valueOf())?'':value.toLocaleString('zh-CN',{month:'numeric',day:'numeric',hour:'2-digit',minute:'2-digit',hour12:false})
}
const sizeLabel=(size:number)=>size>=1024*1024?`${(size/1024/1024).toFixed(1)} MB`:`${Math.max(1,Math.ceil(size/1024))} KB`

export function PetCoursework(){
 const pet=useFox()
 const [file,setFile]=useState<FileInfo|null>(null),[options,setOptions]=useState<CourseworkCandidate[]>([]),[matches,setMatches]=useState<CourseworkCandidate[]>([]),[target,setTarget]=useState<CourseworkCandidate|null>(null)
 const [note,setNote]=useState(''),[stageProgress,setStageProgress]=useState<number|null>(null)
 const [loading,setLoading]=useState(true),[busy,setBusy]=useState(false),[choosing,setChoosing]=useState(false),[query,setQuery]=useState(''),[confirmed,setConfirmed]=useState(false),[resolution,setResolution]=useState(false),[agentChoice,setAgentChoice]=useState<CourseworkCandidate|null>(null),[agentMessage,setAgentMessage]=useState(''),[error,setError]=useState('')
 const input=useRef<HTMLInputElement>(null),search=useRef<HTMLInputElement>(null),revision=useRef(0),lock=useRef(false)
 const reload=useCallback(async()=>{
  const version=++revision.current
  setLoading(true);setError('');setFile(null);setConfirmed(false);setResolution(false);setOptions([]);setMatches([]);setTarget(null);setAgentChoice(null);setAgentMessage('');setChoosing(false);setQuery('')
  try{
   const current=await request<FileInfo|null>('info')
   if(revision.current!==version)return
   setFile(current);setNote(current?.note??'')
   if(current?.state!=='preview')return
   const candidates=await request<CourseworkCandidate[]>('suggest')
   if(revision.current!==version)return
   const suggested=suggestCoursework(current.name,candidates)
   setOptions(candidates);setMatches(suggested.candidates);setTarget(suggested.selected);setChoosing(!suggested.selected&&candidates.length>0)
  }catch(reason){if(revision.current===version)setError(String(reason))}
  finally{if(revision.current===version)setLoading(false)}
 },[])
 useEffect(()=>{
  const reset=listen('pet-coursework-reset',()=>void reload())
  const hidden=listen('pet-coursework-hidden',()=>{setConfirmed(false);setResolution(false)})
  void reload()
  return()=>{revision.current++;void reset.then(fn=>fn()).catch(()=>{});void hidden.then(fn=>fn()).catch(()=>{})}
 },[reload])
 const run=async(work:()=>Promise<void>)=>{
  if(lock.current)return
  const version=revision.current
  lock.current=true;setBusy(true);setError('')
  try{await work()}catch(reason){if(revision.current===version)setError(String(reason))}
  finally{lock.current=false;setBusy(false)}
 }
 const saveNote=()=>file?.state==='preview'?request('saveNote',{draftId:file.id,note}):Promise.resolve()
 const hide=async()=>{setConfirmed(false);setResolution(false);try{await saveNote();await request('hide')}catch(reason){setError(String(reason))}}
 useEffect(()=>{const onKey=(event:KeyboardEvent)=>{if(event.key==='Escape'){event.preventDefault();void hide()}};window.addEventListener('keydown',onKey);return()=>window.removeEventListener('keydown',onKey)},[file?.id,file?.state,note])
 const select=(candidate:CourseworkCandidate)=>{setTarget(candidate);setConfirmed(false);setChoosing(false);setQuery('')}
 const chooseOther=()=>{setChoosing(true);setConfirmed(false);requestAnimationFrame(()=>search.current?.focus())}
 const pick=(selected:File|undefined)=>{
  if(!selected)return
  void run(async()=>{
   try{await stageCourseworkFile(selected,(done,total)=>setStageProgress(Math.floor(done*100/total)))}finally{setStageProgress(null)}
  })
 }
 const submit=()=>void run(async()=>{
  if(!file||!target||!confirmed)return
  const version=revision.current
  setConfirmed(false)
  try{await request('submit',{draftId:file.id,course:target.courseId,assignment:target.assignmentId,note,confirmed:true})}
  finally{const updated=await request<FileInfo|null>('info');if(revision.current===version)setFile(updated)}
 })
 const askAgent=()=>void run(async()=>{
  if(!file)return
  const version=revision.current
  const choice=await request<CourseworkCandidate|null>('agentSuggest',{draftId:file.id,confirmed:true})
  if(revision.current===version){setAgentChoice(choice);setAgentMessage(choice?'模型建议，请核对后选择。':'模型没有找到可靠匹配，请自己选择。')}
 })
 const readReceipt=()=>void run(async()=>{if(!file)return;const result=await request<Receipt>('receipt',{course:file.course,assignment:file.assignment});setFile(old=>old?.id===file.id?{...old,receipt:result}:old)})
 const term=query.trim().toLocaleLowerCase()
 const ranked=[...matches,...options.filter(option=>!matches.includes(option))]
 const listed=ranked.filter(option=>`${option.courseName} ${option.title}`.toLocaleLowerCase().includes(term))
 const preview=file?.state==='preview',pending=file?.state==='unknown'
 return <section className={`xm-pet-menu theme-${pet.theme} xm-pet-coursework`} aria-label="小狐狸交件">
  <header className="xm-coursework-header"><h1>提交作业</h1><button className="xm-coursework-close" aria-label="关闭窗口，保留草稿" onClick={()=>void hide()}>×</button></header>
  <input type="file" ref={input} hidden onChange={event=>{pick(event.currentTarget.files?.[0]);event.currentTarget.value=''}}/>
  <main className="xm-coursework-body" aria-busy={loading||busy}>
   {!file&&!loading&&<div className="xm-coursework-empty"><strong>交给小狐狸一份作业</strong><p>拖到狐狸身上，或选择文件和压缩包。</p><button className="xm-coursework-submit" onClick={()=>input.current?.click()} disabled={busy}>选择文件</button></div>}
   {file&&<>
    <div className="xm-coursework-file"><span className="xm-coursework-file-mark" aria-hidden="true">{file.name.match(/\.([a-z0-9]{1,4})$/i)?.[1].toUpperCase()??'文件'}</span><div><strong>{file.name}</strong>{file.size>0&&<small>{sizeLabel(file.size)}</small>}</div>{preview&&<button className="xm-coursework-link" disabled={busy} onClick={()=>input.current?.click()}>更换</button>}</div>
    {preview&&<section className="xm-coursework-destination" aria-label="提交目标">
     <div className="xm-coursework-section-title"><h2>提交到</h2>{target&&<button className="xm-coursework-link" disabled={busy} onClick={chooseOther}>更改作业</button>}</div>
     {target&&<div className="xm-coursework-target"><strong>{target.title}</strong><small>{target.courseName}{dateLabel(target.dueAt)&&`　截止 ${dateLabel(target.dueAt)}`}</small></div>}
     {!target&&!choosing&&!loading&&<p>没有已同步的本学期待交作业。连接学校后，狐狸会在后台检查。</p>}
     {choosing&&<div className="xm-coursework-chooser"><input ref={search} type="search" aria-label="搜索本学期待交作业" placeholder="搜索课程或作业" value={query} onChange={event=>setQuery(event.target.value)}/><ul aria-label="本学期待交作业">{listed.map(option=><li key={`${option.courseId}:${option.assignmentId}`}><button disabled={busy} onClick={()=>select(option)}><span>{option.title}</span><small>{option.courseName}{dateLabel(option.dueAt)&&`　${dateLabel(option.dueAt)}`}</small></button></li>)}</ul>{!listed.length&&<p>没有符合条件的作业。</p>}</div>}
     {!target&&options.length>0&&<details className="xm-coursework-agent"><summary>用 AI 帮我找</summary><p>将文件基本名称和最多 8 条候选标题发给已配置的 AI 服务，不发送文件内容。</p><button className="xm-coursework-link" disabled={busy} onClick={askAgent}>同意并获取建议</button>{agentMessage&&<p role="status">{agentMessage}</p>}{agentChoice&&<button disabled={busy} onClick={()=>select(agentChoice)}>{agentChoice.courseName} / {agentChoice.title}</button>}</details>}
    </section>}
    {preview&&<label className="xm-coursework-note"><span>提交备注 <small>选填</small></span><textarea value={note} rows={3} maxLength={2000} disabled={busy} placeholder="写给老师的说明" onBlur={()=>void saveNote().catch(()=>{})} onChange={event=>{setNote(event.target.value);setConfirmed(false)}}/></label>}
    {file.state==='submitted'&&<p role="status">校方已返回提交回执{file.receipt?.attempt!=null?`，第 ${file.receipt.attempt} 次提交`:''}。</p>}
    {file.state==='sending'&&<p role="status">正在等待校方回执…</p>}
    {pending&&<><p role="alert">本次提交结果未确认。请查回执，避免重复提交。</p><button disabled={busy} onClick={readReceipt}>查询校方回执</button>{file.receipt&&<><p>校方当前记录为 {file.receipt.workflow_state??'未知'}，已提交 {file.receipt.attempt??'未知'} 次。</p><label><input type="checkbox" checked={resolution} onChange={event=>setResolution(event.target.checked)}/>我已到校方页面核实结果</label><button disabled={busy||!resolution} onClick={()=>void run(async()=>{await request('resolve',{course:file.course,assignment:file.assignment,confirmed:true});setFile(await request<FileInfo>('info'))})}>结束这次交件</button></>}</>}
    {file.state==='resolved'&&<p role="status">已结束这次交件。</p>}
   </>}
   {stageProgress!==null&&<p role="status">正在保存本地文件 {stageProgress}%</p>}{loading&&<p role="status">正在读取待交作业…</p>}{error&&<p role="alert">{error}</p>}
  </main>
  {preview&&<footer className="xm-coursework-footer"><label><input type="checkbox" checked={confirmed} disabled={!target||choosing||busy} onChange={event=>setConfirmed(event.target.checked)}/>我已核对作业、文件和备注</label><div><button className="xm-coursework-link" disabled={busy} onClick={()=>void run(async()=>{await request('cancel',{draftId:file.id});await reload()})}>取消交件</button><button className="xm-coursework-submit" disabled={!confirmed||!target||busy||choosing} onClick={submit}>确认提交</button></div></footer>}
 </section>
}
