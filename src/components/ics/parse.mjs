const text=s=>s.replace(/\\n/gi,'\n').replace(/\\([,;\\])/g,'$1');
export function parseIcs(input,{from,to}){
 if(!/^\d{4}-\d{2}-\d{2}$/.test(from)||!/^\d{4}-\d{2}-\d{2}$/.test(to)||from>to)throw Error('请选择有效的学期起止日期');
 if(input.length>2_000_000||!input.includes('BEGIN:VCALENDAR'))throw Error('不是支持的日历文件（最大2MB）');
 const items=[],warnings=[],seen=new Set();let block=null;
 for(const line of input.replace(/\r\n[ \t]|\n[ \t]/g,'').split(/\r?\n/)){
 if(/^BEGIN:(VEVENT|VTODO)$/.test(line)){block={type:line.slice(6),fields:{}};continue;}
 if(/^END:(VEVENT|VTODO)$/.test(line)&&block){const b=block;block=null;try{
 const f=b.fields;if(f.RRULE||f.RDATE||f.EXDATE||f['RECURRENCE-ID']||f.STATUS?.value==='CANCELLED')throw Error('重复、例外或取消记录暂不导入');
 if(!f.UID?.value||!f.SUMMARY?.value)throw Error('缺少UID或标题');
 const uid=f.UID.value;if(seen.has(uid)){const index=items.findIndex(v=>v.uid===uid);if(index>=0)items.splice(index,1);throw Error('重复UID，相关记录均跳过，需核对原文件版本');}seen.add(uid);
 const startProp=f.DUE||f.DTSTART;if(!startProp)throw Error('缺少开始或截止日期');
 const parse=p=>{const v=p.value;if(/^\d{8}$/.test(v)&&(!p.params||p.params===';VALUE=DATE')){const d=v.slice(0,4)+'-'+v.slice(4,6)+'-'+v.slice(6);if(new Date(d).toISOString().slice(0,10)!==d)throw Error('无效日期');return {value:d,allDay:true};}const zone=p.params.replace(/^;TZID="?([^";]+)"?$/,'$1');const offset=['Asia/Shanghai','Asia/Hong_Kong'].includes(zone)?8:zone==='UTC'?0:null;
 if((p.params&&offset===null)||!/^\d{8}T\d{6}Z?$/.test(v)||(!v.endsWith('Z')&&offset===null)||(v.endsWith('Z')&&p.params))throw Error('浮动时间或未知TZID不支持，未猜测时区');
 const parts=v.match(/^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})Z?$/).slice(1).map(Number);const [y,m,day,h,min,sec]=parts;if(y<2000||y>2100||h>23||min>59||sec>59)throw Error('时间范围不支持');const local=new Date(Date.UTC(y,m-1,day,h,min,sec));if(local.getUTCMonth()!==m-1||local.getUTCDate()!==day)throw Error('无效时间');const d=new Date(+local-(offset??0)*3600000);return {value:d.toISOString(),allDay:false};};
 const start=parse(startProp),end=f.DTEND?parse(f.DTEND):null;if(end&&(end.allDay!==start.allDay||end.value<=start.value))throw Error('结束时间无效');
 if(start.allDay&&end&&(+new Date(end.value)-+new Date(start.value))!==86400000)throw Error('多日全天事件暂不支持，未截断为一天');
 const date=startProp.value.slice(0,4)+'-'+startProp.value.slice(4,6)+'-'+startProp.value.slice(6,8);if(date<from||date>to){warnings.push('范围外记录已跳过');continue;}
 items.push({uid,title:text(f.SUMMARY.value).slice(0,400),start:start.value,end:end?.value??null,allDay:start.allDay,kind:f.DUE||b.type==='VTODO'?'deadline':start.allDay?'all-day':'event'});
 }catch(e){warnings.push(e.message);}continue;}
 if(block){const i=line.indexOf(':');if(i<0)continue;const head=line.slice(0,i),name=head.split(';')[0];if(block.fields[name]){warnings.push('重复字段记录需核对');block.fields.RRULE={value:'unsupported'};}else block.fields[name]={params:head.slice(name.length),value:line.slice(i+1)};}
 }
 if(block)warnings.push('文件末尾记录不完整');return {items,warnings};
}
