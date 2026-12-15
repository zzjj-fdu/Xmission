import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import ts from 'typescript';
const source=await readFile('src/onboarding/cgPlayer.ts','utf8').catch(()=> 'export const createCgPlayer = () => {throw new Error("CG playback not implemented");}; export const normalizeCgTime=()=>0; export const legacyCgTime=()=>0;');
const code=ts.transpileModule(source,{compilerOptions:{module:ts.ModuleKind.ESNext,target:ts.ScriptTarget.ES2022}}).outputText;
const {createCgPlayer,normalizeCgTime,legacyCgTime}=await import('data:text/javascript;base64,'+Buffer.from(code).toString('base64'));
assert.equal(normalizeCgTime(24.5),24.5,'resume must preserve seconds, rather than an old slideshow frame');
assert.equal(normalizeCgTime(NaN),0);assert.equal(normalizeCgTime(-1),0);assert.equal(normalizeCgTime(999),0);
assert.equal(legacyCgTime(15),37.65,'legacy mirror-sea checkpoint maps to the same scene in the CG');
class Media extends EventTarget {
  currentTime=0;duration=71.55;readyState=0;paused=true;ended=false;blocked=false;pending;
  pause(){this.paused=true;this.dispatchEvent(new Event('pause'));}
  async play(){if(this.blocked)throw Error('NotAllowedError');if(this.pending)await this.pending;this.paused=false;this.dispatchEvent(new Event('play'));}
  load(){}emit(type){this.dispatchEvent(new Event(type));}
}
const flush=async()=>{for(let i=0;i<15;i++)await Promise.resolve();};
function fixture(options={}){const media=new Media();const states=[],checkpoints=[];let completed=0;
 const player=createCgPlayer({media,motion:true,...options,onState:s=>states.push(s),onTime:t=>checkpoints.push(t),onComplete:()=>completed++});
 return {media,player,states,checkpoints,state:()=>states.at(-1),completed:()=>completed};}
const resumed=fixture({initialTime:24.5});resumed.media.readyState=1;resumed.media.emit('loadedmetadata');await flush();
assert.equal(resumed.media.currentTime,24.5);assert.equal(resumed.state().playing,true);
resumed.media.currentTime=27.7;resumed.media.emit('timeupdate');resumed.player.pause();assert.equal(resumed.checkpoints.at(-1),27.7);
resumed.media.currentTime=71.55;resumed.media.ended=true;resumed.media.emit('ended');resumed.media.emit('ended');
assert.equal(resumed.completed(),1,'ending advances only once');resumed.player.dispose();
const reduced=fixture({motion:false});reduced.media.readyState=1;reduced.media.emit('loadedmetadata');await flush();assert.equal(reduced.state().playing,false);
reduced.player.play();await flush();assert.equal(reduced.state().playing,true,'manual play is permitted with reduced motion');reduced.player.dispose();
const blocked=fixture();blocked.media.blocked=true;blocked.media.readyState=1;blocked.media.emit('loadedmetadata');await flush();assert.equal(blocked.state().audioBlocked,true);
blocked.media.blocked=false;blocked.player.play();await flush();assert.equal(blocked.state().playing,true);blocked.player.dispose();
const late=fixture();let release;late.media.pending=new Promise(r=>release=r);late.media.readyState=1;late.media.emit('loadedmetadata');late.player.dispose();release();await flush();
assert.equal(late.media.paused,true,'leaving while play is pending cannot leave sound running');late.media.emit('ended');assert.equal(late.completed(),0);
const failure=fixture();failure.media.emit('error');assert.ok(failure.state().error);failure.player.retry();assert.equal(failure.state().error,'');failure.player.dispose();
console.log('CG playback: seconds resume, legacy migration, manual/reduced playback, blocked autoplay, late cleanup, retry, single completion passed.');
