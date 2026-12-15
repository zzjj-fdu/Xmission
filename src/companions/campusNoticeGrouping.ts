import type {CampusPetNotice} from './usePetCampusReminders'
/** One visible message refers to one course, task and attachment directory. */
export function campusNoticeBatch(notices:CampusPetNotice[]):CampusPetNotice[]{
 const key=(n:CampusPetNotice)=>JSON.stringify([n.courseId??'',n.taskId??'', [...new Set((n.paths??[]).map(p=>p.replace(/\\/g,'/').replace(/\/[^/]*$/,'')))].sort()])
 if(!notices.length)return[];const group=key(notices[0]);return notices.filter(n=>key(n)===group).slice(0,6)
}
