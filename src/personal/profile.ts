/** Personal facts are evidence, never blanket authorization. Pure domain module. */
export type Source = 'user' | 'observed' | 'inferred';
export type FactValue = string | number | boolean | readonly string[];
export interface Fact { id:string; value:FactValue; source:Source; confirmed:boolean; capturedAt:string; expiresAt?:string; hard:boolean; evidence:string }
export interface Snapshot { version:number; facts:readonly Fact[]; history:readonly Revision[] }
export interface Revision { version:number; facts:readonly Fact[] }
export interface Slot { id:string; applicable:boolean; sensitive:boolean; state:'unanswered'|'answered'|'skipped'; confirmed:boolean }
export function coverage(slots:readonly Slot[]) {
 const applicable=slots.filter(s=>s.applicable&&!(s.sensitive&&s.state==='skipped'));
 const completed=applicable.filter(s=>s.state==='answered'&&s.confirmed).length;
 return {completed,total:applicable.length,ratio:applicable.length?completed/applicable.length:0,canFinish:applicable.length===0||completed/applicable.length>=0.7,label:'适用资料完善度（非人格准确率）'};
}
const cloneFact=(f:Fact):Fact=>({...f,value:Array.isArray(f.value)?[...f.value]:f.value});
export function updateProfile(current:Snapshot,expectedVersion:number,changes:readonly Fact[],now:string):Snapshot {
 if(current.version!==expectedVersion)throw new Error('画像已更新，请先读取最新版本');
 if(!Number.isFinite(Date.parse(now)))throw new Error('更新时间无效');
 const facts=current.facts.map(cloneFact);
 for(const change of changes){
  if(!change.id||!change.evidence||!Number.isFinite(Date.parse(change.capturedAt)))throw new Error('画像来源不完整');
  if(change.expiresAt&&(!Number.isFinite(Date.parse(change.expiresAt))||Date.parse(change.expiresAt)<=Date.parse(now)))throw new Error('画像已过期');
  if(change.hard&&!(change.source==='user'&&change.confirmed))throw new Error('硬约束需要用户明确确认');
  const index=facts.findIndex(f=>f.id===change.id),previous=facts[index];
  if(previous?.source==='user'&&previous.confirmed&&!(change.source==='user'&&change.confirmed))throw new Error('不能覆盖用户已确认资料');
  if(index<0)facts.push(cloneFact(change));else facts[index]=cloneFact(change);
 }
 return {version:current.version+1,facts,history:[...current.history.map(r=>({version:r.version,facts:r.facts.map(cloneFact)})),{version:current.version,facts:current.facts.map(cloneFact)}]};
}
export function activeFacts(snapshot:Snapshot,now:string){
 if(!Number.isFinite(Date.parse(now)))throw new Error('时间无效');
 return snapshot.facts.filter(f=>f.confirmed&&(!f.expiresAt||Date.parse(f.expiresAt)>Date.parse(now)));
}
export interface NavigationChoice { student:boolean; shiftWorker:boolean; overrides?:{courses?:boolean; shifts?:boolean} }
export function navigationSuggestion(choice:NavigationChoice){return {courses:choice.overrides?.courses??choice.student,shifts:choice.overrides?.shifts??choice.shiftWorker};}
export type Dimension='extraversion'|'agreeableness'|'conscientiousness'|'emotionalStability'|'intellectImagination';
export interface FixedItem { readonly id:string; readonly dimension:Dimension; readonly wording:string; readonly reverse:boolean }
export interface Instrument { readonly version:string; readonly reviewed:boolean; readonly items:readonly FixedItem[] }
/** Only a reviewed complete ten-item dimension can produce its raw score. No population percentile. */
export function dimensionScore(instrument:Instrument,dimension:Dimension,answers:Readonly<Record<string,number|undefined>>){
 const items=instrument.items.filter(i=>i.dimension===dimension);
 if(!instrument.reviewed||items.length!==10||new Set(items.map(i=>i.id)).size!==10)return null;
 if(items.some(i=>!Number.isInteger(answers[i.id])||answers[i.id]!<1||answers[i.id]!>5))return null;
 return {dimension,raw:items.reduce((sum,i)=>sum+(i.reverse?6-answers[i.id]!:answers[i.id]!),0),min:10,max:50,instrumentVersion:instrument.version};
}
export function fixedQuestion(item:FixedItem){return item.wording;} // LLM must not rewrite fixed items.
export interface LifeContext { answered:readonly string[]; student:boolean; shiftWorker:boolean; needsCourses?:boolean }
export function nextLifeQuestion(context:LifeContext):string|null {
 const applicable=['F1','F2','F3',...(context.student?['S1']:[]),...(context.needsCourses?['S2']:[]),...(context.shiftWorker?['W1']:[]),'C1','L1','L2','R1','P1','P2','K1'];
 return applicable.find(id=>!context.answered.includes(id))??null;
}
export interface PersonalityPresentation { dimension:Dimension; scientificLabel:string; dailyDescription:string; caveat:string }
export function describeDimension(dimension:Dimension):PersonalityPresentation {
 const descriptions:Record<Dimension,[string,string]>={extraversion:['外向性','探索独处与交流哪种安排更适合你'],agreeableness:['宜人性','探索照顾他人与保留自己时间的平衡'],conscientiousness:['尽责性','探索结构化计划与灵活安排的偏好'],emotionalStability:['情绪稳定性','探索压力下更舒服的节奏与支持'],intellectImagination:['智性／想象力','探索熟悉方法与新尝试的偏好']};
 const [scientificLabel,dailyDescription]=descriptions[dimension];
 return {dimension,scientificLabel,dailyDescription,caveat:'这是连续维度的自报描述，不是能力、职业适配或健康诊断；建议可修改，不覆盖硬时间约束。'};
}
export function schedulingConstraints(snapshot:Snapshot,now:string){return activeFacts(snapshot,now).filter(f=>f.hard&&f.source==='user');}
