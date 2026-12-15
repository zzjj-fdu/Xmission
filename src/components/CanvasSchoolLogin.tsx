import {useEffect,useRef,useState} from 'react'
import {invoke} from '@tauri-apps/api/core'
import {PixelSelect} from './PixelSelect'
import {JrpgButton} from './JrpgButton'
import {IcsImport} from './ics/IcsImport'
import './OriginalFudanConnection.css'
type LoginStatus={connected:boolean;rememberLogin?:boolean;rememberLoginAvailable?:boolean}
type School={id:string;name:string;origin:string;available:boolean;reason?:string}
export function CanvasSchoolLogin({onConnected,onDisconnected,connectedLabel='继续',reconnect=false,settings=false,connectionStatus}:{onConnected?:(schoolId:string)=>void;onDisconnected?:()=>void;connectedLabel?:string;reconnect?:boolean;settings?:boolean;connectionStatus?:boolean}){
 const [schools,setSchools]=useState<School[]>([]),[school,setSchool]=useState('fudan'),[connected,setConnected]=useState(false),[busy,setBusy]=useState(false),[pending,setPending]=useState(false),[error,setError]=useState('')
 const generation=useRef(0),locked=useRef(false),attempt=useRef<string>()
 const [showImport,setShowImport]=useState(false),[loading,setLoading]=useState(true)
 const [remember,setRemember]=useState(false),[rememberAvailable,setRememberAvailable]=useState(false)
 const request=<T,>(request:Record<string,unknown>)=>invoke<T>('original_fudan_request',{request})
 useEffect(()=>{let alive=true;void Promise.all([request<School[]>({kind:'schools'}),request<LoginStatus>({kind:'status'})]).then(([items,status])=>{if(alive){setSchools(items);setConnected(status.connected);setRemember(Boolean(status.rememberLogin));setRememberAvailable(Boolean(status.rememberLoginAvailable))}}).catch(()=>{if(alive)setError('无法读取学校连接')}).finally(()=>{if(alive)setLoading(false)});return()=>{alive=false;generation.current++;const attemptId=attempt.current;attempt.current=undefined;if(attemptId)void request({kind:'cancelLoginAttempt',attemptId}).catch(()=>{})}},[])
 const changeRemember=async(enabled:boolean)=>{
  if(locked.current) return
  locked.current=true
  setBusy(true)
  setError('')
  try{
   const result=await request<{rememberLogin:boolean}>({kind:'setRememberLogin',enabled})
   setRemember(result.rememberLogin)
  }catch(e){setError(String(e))}
  finally{locked.current=false;setBusy(false)}
 }
 const chosen=schools.find(item=>item.id===school)
 const login=async()=>{if(locked.current||!chosen?.available)return;locked.current=true;const version=++generation.current;setBusy(true);setPending(true);setError('');const attemptId=crypto.randomUUID();attempt.current=attemptId;try{const result=await request<{connected:boolean}>({kind:'loginSchool',schoolId:school,attemptId});if(version===generation.current&&result.connected){attempt.current=undefined;setConnected(true);setPending(false);onConnected?.(school)}}catch(e){if(version===generation.current)setError(String(e))}finally{if(version===generation.current){locked.current=false;setBusy(false)}}}
 const cancel=async()=>{generation.current++;locked.current=true;setBusy(true);try{await request({kind:'cancelLoginAttempt',attemptId:attempt.current});attempt.current=undefined;setPending(false);setError('')}catch(e){setError(String(e))}finally{locked.current=false;setBusy(false)}}
 const isConnected=connectionStatus??connected
 const disconnect=async()=>{
  if(locked.current||(!isConnected&&!reconnect))return
  locked.current=true
  setBusy(true)
  setError('')
  try{
   await request({kind:'disconnect'})
   setConnected(false)
   onDisconnected?.()
   try{
    const status=await request<LoginStatus>({kind:'status'})
    setRemember(Boolean(status.rememberLogin))
    setRememberAvailable(Boolean(status.rememberLoginAvailable))
   }catch{setRememberAvailable(false);setError('已退出，暂时无法读取登录偏好')}
  }catch{setError('无法退出校园连接，请重试')}
  finally{locked.current=false;setBusy(false)}
 }
 const schoolPicker=<label>学校<PixelSelect aria-label="学校" disabled={loading||busy||pending||!schools.length} value={school}
  onChange={e=>{setSchool(e.target.value);setShowImport(false);setError('')}}>
  {!schools.length&&<option value="fudan">{loading?'正在读取…':'暂无学校'}</option>}
  {schools.map(item=><option key={item.id} value={item.id}>{item.name}</option>)}
 </PixelSelect></label>
 const loginLabel=pending?(busy?'登录中…':'重试登录'):reconnect?'重新登录':'登录'
 const cancelButton=pending&&<JrpgButton variant="ghost" onClick={()=>void cancel()}>取消登录</JrpgButton>
 return <section className="original-fudan" aria-label="学校连接">
  {settings?<div className="campus-actions campus-settings-actions">
   {schoolPicker}
   <JrpgButton disabled={busy||!chosen?.available||(isConnected&&!reconnect&&!pending)} onClick={()=>void login()}>{loginLabel}</JrpgButton>
   <JrpgButton variant="ghost" disabled={loading||busy||pending||(!isConnected&&!reconnect)} onClick={()=>void disconnect()}>退出</JrpgButton>
   {cancelButton}
  </div>:<div className="campus-fields">{schoolPicker}</div>}
  {chosen&&!chosen.available&&<>
   <p role="status">{chosen.reason}</p>
   <JrpgButton variant="ghost" onClick={()=>setShowImport(v=>!v)}>{showImport?'收起日历导入':'导入本校 Canvas 日历'}</JrpgButton>
   {showImport&&<IcsImport key={school} onImport={(source,items)=>invoke('import_local_ics',{source:school+':'+source,items})}/>}
  </>}
  {chosen?.available&&!settings&&<>
   <p role="status">{connected&&!reconnect?'已连接复旦 eLearning':'在校方窗口完成登录，验证成功后窗口会自动关闭。'}</p>
   <div className="campus-actions">
    {connected&&!pending&&!reconnect
     ?<JrpgButton onClick={()=>onConnected?.(school)}>{connectedLabel}</JrpgButton>
     :<JrpgButton disabled={busy} onClick={()=>void login()}>{loginLabel==='登录'?'连接学校':loginLabel}</JrpgButton>}
    {cancelButton}
   </div>
  </>}
  {school==='fudan'&&rememberAvailable&&<label>
   <input type="checkbox" checked={remember} disabled={busy||pending} onChange={e=>void changeRemember(e.target.checked)}/>
   在本机记住登录
  </label>}
  {school==='fudan'&&remember&&<p>校方窗口提示保存密码时，选择保存。校方要求验证码时，在登录窗口完成验证。</p>}
  {error&&<p role="alert">{error}</p>}
 </section>
}
