export type IcsItem={uid:string;title:string;start:string;end:string|null;allDay:boolean;kind:'event'|'deadline'|'all-day'};
export function parseIcs(input:string,range:{from:string;to:string}):{items:IcsItem[];warnings:string[]};
