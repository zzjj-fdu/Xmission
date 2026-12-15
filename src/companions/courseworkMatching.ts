/** Suggestions only. Matching never authorizes a school write. */
export type CourseworkCandidate={courseId:number;courseName:string;assignmentId:number;title:string;dueAt?:string|null;period?:string}
export function suggestCoursework(filename:string,candidates:CourseworkCandidate[]){
 const normalize=(s:string)=>s.normalize('NFKC').toLocaleLowerCase().replace(/[^\p{L}\p{N}]/gu,'')
 const name=normalize(filename.replace(/\.(zip|rar|7z|pdf|docx?|pptx?|xlsx?|txt)$/i,''))
 const ranked=candidates.map(candidate=>{const title=normalize(candidate.title),course=normalize(candidate.courseName),titleMatch=title.length>=3&&name.includes(title),courseMatch=course.length>=3&&name.includes(course),generic=/^(作业|实验|报告|homework|assignment|hw)\d*$/.test(title);return{candidate,score:(titleMatch?(generic?60:100):0)+(courseMatch?40:0)}}).filter(row=>row.score>0).sort((a,b)=>b.score-a.score)
 const first=ranked[0],selected=first&&first.score>=100&&first.candidate.period==='current'&&(!ranked[1]||ranked[1].score<first.score)?first.candidate:null
 return{candidates:ranked.map(r=>r.candidate),selected}
}
