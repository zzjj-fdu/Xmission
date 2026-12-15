export type TermCourse={term?:{name?:string;start_at?:string|null;end_at?:string|null};start_at?:string|null;end_at?:string|null;restrict_enrollments_to_course_dates?:boolean};
export function coursePeriod(c:TermCourse,now=Date.now()):'current'|'past'|'future'|'unknown'{
 const period=c.restrict_enrollments_to_course_dates?c:c.term;
 if(!period?.start_at||!period.end_at)return 'unknown';
 const start=Date.parse(period.start_at),end=Date.parse(period.end_at);
 if(!Number.isFinite(start)||!Number.isFinite(end)||end<=start)return 'unknown';
 return now<start?'future':now>=end?'past':'current';
}
export function assignmentText(html?:string):string{
 if(!html)return '校方未提供文字要求，请打开官方作业页面查看附件和完整格式。';
 const doc=new DOMParser().parseFromString(html,'text/html');
 doc.querySelectorAll('script,style,iframe,object,embed').forEach(node=>node.remove());
 doc.querySelectorAll('br').forEach(node=>node.replaceWith('\n'));
 doc.querySelectorAll('p,div,li,h1,h2,h3').forEach(node=>node.append('\n'));
 return doc.body.textContent?.trim()||'请在官方作业页面查看完整要求。';
}

export function submissionLabel(types?:string[]):string{
 const names:Record<string,string>={online_upload:'文件',online_text_entry:'文字',online_url:'网址',media_recording:'录音或视频',external_tool:'校方外部工具',online_quiz:'测验',on_paper:'纸质提交',none:'无需提交'};
 return types?.map(t=>names[t]||'官方页面提交').join('、')||'请查看官方页面';
}
export function canSubmit(types?:string[],locked?:boolean):boolean{return !locked&&!!types?.some(t=>t==='online_upload'||t==='online_text_entry');}
