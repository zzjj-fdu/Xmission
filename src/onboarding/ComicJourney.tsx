import { useEffect, useRef, useState } from 'react';
import { convertFileSrc, isTauri } from '@tauri-apps/api/core';
import { resolveResource } from '@tauri-apps/api/path';
import { cgPoster, createCgPlayer, normalizeCgTime, type CgState } from './cgPlayer';
import './comic-journey.css';

export function ComicJourney({ initialTime = 0, motion, muted = false, saving, onTime, onContinue }: {
  initialTime?: number; motion: boolean; muted?: boolean; saving: boolean; onTime: (seconds: number) => void; onContinue: () => void;
}) {
  const video = useRef<HTMLVideoElement>(null);
  const player = useRef<ReturnType<typeof createCgPlayer>>();
  const callbacks = useRef({ onTime, onContinue }); callbacks.current = { onTime, onContinue };
  const motionRef = useRef(motion); motionRef.current = motion;
  const [src, setSrc] = useState('');
  const [sourceError, setSourceError] = useState('');
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<CgState>(() => ({ time: normalizeCgTime(initialTime), playing: false, loading: true, error: '', audioBlocked: false, ended: false }));
  useEffect(() => {
    let alive = true; setSourceError('');
    void (async () => isTauri() ? convertFileSrc(await resolveResource('onboarding/intro-cg.mp4')) : '/onboarding/intro-cg.mp4')()
      .then(url => { if (alive) setSrc(url); }).catch(() => { if (alive) setSourceError('视频文件暂时无法打开，可以重试或跳过。'); });
    return () => { alive = false; };
  }, [attempt]);
  useEffect(() => {
    if (!src || !video.current) return;
    const preference = window.matchMedia('(prefers-reduced-motion: reduce)');
    const current = createCgPlayer({
      media: video.current, initialTime, motion: motionRef.current && !preference.matches,
      onState: setState, onTime: time => callbacks.current.onTime(time), onComplete: () => callbacks.current.onContinue(),
    });
    player.current = current;
    const visibility = () => { if (document.hidden) current.pause(); };
    const reduce = () => { current.setMotion(motionRef.current && !preference.matches); if (preference.matches) current.pause(); };
    document.addEventListener('visibilitychange', visibility); preference.addEventListener('change', reduce);
    return () => { current.dispose(); player.current = undefined; document.removeEventListener('visibilitychange', visibility); preference.removeEventListener('change', reduce); };
  }, [src]);
  useEffect(() => { player.current?.setMotion(motion && !window.matchMedia('(prefers-reduced-motion: reduce)').matches); }, [motion]);
  useEffect(() => { if (saving) player.current?.pause(); }, [saving]);
  return <section className="inn-journey" aria-label="狐狸带你环游世界">
    <video className="inn-journey-video" ref={video} src={src || undefined} poster={cgPoster} preload="metadata" muted={muted} playsInline aria-label="小狐狸的旅行，含字幕与配乐" />
    {(sourceError || state.loading || state.error) && <div className="inn-journey-notice" role="status">{sourceError || state.error || '影片正在载入…'}{(sourceError || state.error) && <button onClick={() => sourceError ? setAttempt(v => v + 1) : player.current?.retry()}>重试</button>}</div>}
    {state.audioBlocked && <div className="inn-journey-notice" role="status">点“播放”开始旅行。</div>}
    <nav className="inn-journey-controls" aria-label="旅行控制">
      <button disabled={saving} onClick={() => state.playing ? player.current?.pause() : state.ended ? onContinue() : player.current?.play()}>{state.playing ? '暂停' : state.ended ? '继续' : '播放'}</button>
      <button disabled={saving} onClick={() => { player.current?.pause(); onContinue(); }}>跳过旅行</button>
    </nav>
  </section>;
}
