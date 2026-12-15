export const cgDuration = 71.55;
export const cgPoster = '/onboarding/intro-poster.jpg';
export const cgLedger = '/onboarding/intro-ledger.jpg';
export const normalizeCgTime = (value: unknown): number =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0 && value <= cgDuration ? value : 0;
export function legacyCgTime(frame: unknown): number {
  if (!Number.isInteger(frame) || (frame as number) < 0 || (frame as number) >= 27) return 0;
  return [0, 7.5, 18.8, 26.8, 32.35, 37.65, 44.5, 50.55, 63.55][Math.floor((frame as number) / 3)];
}
export interface CgState { time: number; playing: boolean; loading: boolean; error: string; audioBlocked: boolean; ended: boolean; }
export function createCgPlayer(options: {
  media: HTMLVideoElement; initialTime?: number; motion: boolean;
  onState: (state: CgState) => void; onTime: (time: number) => void; onComplete: () => void;
}) {
  const media = options.media;
  let alive = true, complete = false, motion = options.motion, lastSaved = -1, playRequest = 0;
  let state: CgState = { time: normalizeCgTime(options.initialTime), playing: false, loading: true, error: '', audioBlocked: false, ended: false };
  const publish = (patch: Partial<CgState>) => { if (alive) { state = { ...state, ...patch }; options.onState({ ...state }); } };
  function checkpoint(force = false) {
    if (!alive || complete) return;
    const time = media.readyState >= 1 ? normalizeCgTime(media.currentTime) : state.time;
    publish({ time });
    if (time !== lastSaved && (force || lastSaved < 0 || Math.abs(time - lastSaved) >= 3)) { lastSaved = time; options.onTime(time); }
  }
  function pause() { ++playRequest; media.pause(); checkpoint(true); publish({ playing: false }); }
  async function play() {
    if (!alive || complete) return;
    const request = ++playRequest;
    try {
      await media.play();
      if (!alive || request !== playRequest) { media.pause(); return; }
      publish({ playing: true, audioBlocked: false, error: '' });
    } catch {
      if (alive && request === playRequest) publish({ playing: false, loading: false, audioBlocked: true });
    }
  }
  function finish() {
    if (!alive || complete) return;
    checkpoint(true); complete = true; ++playRequest;
    media.pause(); publish({ time: cgDuration, playing: false, loading: false, ended: true }); options.onComplete();
  }
  function ready() {
    if (!alive) return;
    media.currentTime = state.time;
    publish({ loading: false, error: '' });
    if (state.time >= cgDuration) finish(); else if (motion) void play();
  }
  const listeners: Record<string, () => void> = {
    loadedmetadata: ready, timeupdate: () => checkpoint(), ended: finish,
    play: () => publish({ playing: true }), pause: () => { checkpoint(true); publish({ playing: false }); },
    waiting: () => publish({ loading: true }), playing: () => publish({ loading: false, playing: true }),
    canplay: () => publish({ loading: false }), error: () => publish({ loading: false, playing: false, error: '视频暂时无法播放，可以重试或跳过。' }),
  };
  for (const [event, handler] of Object.entries(listeners)) media.addEventListener(event, handler);
  publish({});
  if (media.readyState >= 1) ready();
  return {
    play, pause,
    setMotion(value: boolean) { motion = value; if (!motion) pause(); },
    retry() { if (!alive) return; complete = false; publish({ error: '', audioBlocked: false, loading: true }); media.load(); },
    dispose() { if (!alive) return; alive = false; ++playRequest; for (const [event, handler] of Object.entries(listeners)) media.removeEventListener(event, handler); media.pause(); },
  };
}
