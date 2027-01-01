import { type Engine, FAILED, type Heard, OPEN_WAIT, UNREACHED } from './engine';

const HAS_METADATA = 1;
const NETWORK_ERROR = 2;

export function htmlEngine(video: HTMLVideoElement, heard: Heard): Engine {
  let address = '';
  let from: number | null = null;
  let speed = 1;
  let wanted = false;
  let patience: ReturnType<typeof setTimeout> | undefined;

  const play = () => {
    wanted = true;
    void video.play()?.catch(() => heard.playing(false));
  };

  function attach(uri: string) {
    video.src = uri;
    video.load();
  }

  const on: Record<string, () => void> = {
    loadedmetadata() {
      clearTimeout(patience);
      if (!video.videoWidth) return heard.failed(FAILED);
      video.playbackRate = speed;
      if (from !== null) video.currentTime = from;
      from = null;
      heard.ready();
    },
    canplay: () => heard.stalled(false),
    seeked: () => heard.stalled(false),
    waiting: () => heard.stalled(true),
    playing() {
      heard.stalled(false);
      heard.playing(true);
    },
    pause: () => heard.playing(false),
    timeupdate: () => heard.moved(),
    ended() {
      wanted = false;
      heard.playing(false);
      heard.ended();
    },
    error() {
      clearTimeout(patience);
      heard.failed(video.error?.code === NETWORK_ERROR ? UNREACHED : FAILED);
    },
  };

  const listen = (add: boolean) => {
    for (const [name, run] of Object.entries(on)) video[add ? 'addEventListener' : 'removeEventListener'](name, run);
  };

  return {
    element: video,
    under: false,
    open(uri, pieces) {
      address = uri;
      from = null;
      listen(true);
      clearTimeout(patience);
      if (!pieces) patience = setTimeout(() => heard.failed(FAILED), OPEN_WAIT);
      attach(uri);
    },
    play,
    pause() {
      wanted = false;
      video.pause();
    },
    seek(seconds) {
      if (video.readyState < HAS_METADATA) from = seconds;
      else video.currentTime = seconds;
    },
    rate(next) {
      speed = next;
      video.defaultPlaybackRate = next;
      video.playbackRate = next;
    },
    time: () => from ?? video.currentTime,
    duration: () => (Number.isFinite(video.duration) ? video.duration : 0),
    buffered() {
      const { buffered, currentTime } = video;
      for (let n = 0; n < buffered.length; n++) if (buffered.start(n) <= currentTime + 0.5 && buffered.end(n) >= currentTime) return buffered.end(n);
      return currentTime;
    },
    away() {
      const resume = wanted;
      from = from ?? video.currentTime;
      video.pause();
      wanted = resume;
    },
    back() {
      const at = from;
      from = null;
      if (video.error || video.readyState < HAS_METADATA) {
        from = at;
        attach(address);
      }
    },
    close() {
      clearTimeout(patience);
      listen(false);
      wanted = false;
      video.pause();
      video.removeAttribute('src');
      video.load();
    },
  };
}
