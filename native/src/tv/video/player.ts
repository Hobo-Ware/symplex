import { device, onShownChange, screensaver } from '../device';
import { type AVPlay, avplayEngine } from './avplay';
import { type Engine, FAILED, type Heard, UNREACHED } from './engine';
import { seeThrough } from './hole';
import { htmlEngine } from './html';

export type Source = { uri: string; contentType?: 'auto' | 'progressive' | 'hls'; metadata?: unknown };
type Status = 'idle' | 'loading' | 'readyToPlay' | 'error';
type Events = {
  timeUpdate: { currentTime: number; bufferedPosition: number };
  playingChange: { isPlaying: boolean };
  statusChange: { status: Status; error?: { message: string } };
  playToEnd: void;
};
/** Samsung's own player draws under the page. The other one is the page's video element. */
type Kind = 'plane' | 'page';

/** How long a picture may stand still before the server is asked whether it is there. */
const STALL_WAIT = 8000;
const ANSWER_WAIT = 4000;

const avplay = () => (device.kind === 'samsung' ? (globalThis as unknown as { webapis?: { avplay?: AVPlay } }).webapis?.avplay : undefined);

export class VideoPlayer {
  timeUpdateEventInterval = 0;
  preservesPitch = true;
  keepScreenOnWhilePlaying = true;
  playing = false;

  private readonly video = document.createElement('video');
  private plane: HTMLElement | undefined;
  private engine: Engine | undefined;
  private source: Source | undefined;
  private box: HTMLElement | undefined;
  private uncover: (() => void) | undefined;
  private status: Status = 'idle';
  private speed = 1;
  private turn = 0;
  private wanted = false;
  private readonly listeners = new Map<keyof Events, Set<(event: never) => void>>();
  private unwatch: (() => void) | undefined;
  private standing: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    this.video.preload = 'auto';
    this.video.setAttribute('playsinline', '');
    this.video.style.cssText = 'position:absolute;left:0;top:0;width:100%;height:100%';
  }

  addListener<K extends keyof Events>(name: K, run: (event: Events[K]) => void) {
    const all = this.listeners.get(name) ?? new Set();
    this.listeners.set(name, all.add(run));
    return { remove: () => void all.delete(run) };
  }

  private emit<K extends keyof Events>(name: K, event: Events[K]) {
    this.listeners.get(name)?.forEach((run) => (run as (event: Events[K]) => void)(event));
  }

  private become(status: Status, message?: string) {
    if (status === this.status) return;
    this.status = status;
    this.emit('statusChange', { status, ...(message ? { error: { message } } : {}) });
  }

  private now(playing: boolean) {
    if (this.keepScreenOnWhilePlaying) screensaver(!playing);
    if (playing === this.playing) return;
    this.playing = playing;
    this.emit('playingChange', { isPlaying: playing });
  }

  /** What one opened file says. Anything it says after the next one opened is not heard. */
  private hear(kind: Kind): Heard {
    const turn = ++this.turn;
    let ready = false;
    const current = () => turn === this.turn && this.status !== 'error';
    return {
      ready: () => {
        if (!current()) return;
        ready = true;
        this.become('readyToPlay');
      },
      stalled: (yes) => {
        if (!current() || !ready) return;
        this.become(yes ? 'loading' : 'readyToPlay');
        this.standStill(yes);
      },
      moved: () => current() && this.emit('timeUpdate', { currentTime: this.currentTime, bufferedPosition: this.engine!.buffered() }),
      playing: (yes) => current() && this.now(yes),
      ended: () => {
        if (!current()) return;
        this.wanted = false;
        this.emit('playToEnd', undefined);
      },
      failed: (message) => {
        if (!current()) return;
        if (kind === 'plane') return this.reopen('page');
        void this.answers().then((there) => current() && this.give(there ? message : UNREACHED));
      },
    };
  }

  /** Not every set says the server has gone, so a picture that stays still makes us ask. */
  private standStill(stalled: boolean) {
    if (!stalled) {
      clearTimeout(this.standing);
      this.standing = undefined;
      return;
    }
    if (this.standing) return;
    const mine = setTimeout(async () => {
      const there = await this.answers();
      if (this.standing !== mine) return;
      this.standing = undefined;
      if (there) this.standStill(true);
      else this.give(UNREACHED);
    }, STALL_WAIT);
    this.standing = mine;
  }

  private answers() {
    const server = this.source!.uri.split(/\/(?:library|video)\//)[0];
    const limit = new AbortController();
    const timer = setTimeout(() => limit.abort(), ANSWER_WAIT);
    const heard = (there: boolean) => {
      clearTimeout(timer);
      return there;
    };
    return fetch(`${server}/identity`, { signal: limit.signal }).then((reply) => heard(reply.ok), () => heard(false));
  }

  private give(message: string) {
    this.now(false);
    this.drop();
    this.become('error', message);
  }

  private start(kind: Kind) {
    const heard = this.hear(kind);
    const { uri, contentType } = this.source!;
    try {
      this.engine = kind === 'plane' ? avplayEngine(avplay()!, (this.plane ??= plane()), heard) : htmlEngine(this.video, heard);
      this.mount();
      this.engine.rate(this.speed);
      this.engine.open(uri, contentType === 'hls');
    } catch {
      heard.failed(FAILED);
    }
  }

  /** The same file in the other player, from where it was. */
  private reopen(kind: Kind) {
    const at = this.currentTime;
    this.drop();
    this.become('loading');
    this.start(kind);
    if (at > 0) this.engine?.seek(at);
    if (this.wanted) this.engine?.play();
  }

  private mount() {
    if (!this.box || !this.engine) return;
    this.box.appendChild(this.engine.element);
    if (this.engine.under) this.uncover ??= seeThrough(this.box);
  }

  private unmount() {
    this.uncover?.();
    this.uncover = undefined;
    this.engine?.element.remove();
  }

  private drop() {
    this.turn++;
    this.standStill(false);
    this.unmount();
    this.engine?.close();
    this.engine = undefined;
  }

  async replaceAsync(source: Source | null) {
    this.drop();
    this.now(false);
    this.status = 'idle';
    this.wanted = false;
    this.source = source ?? undefined;
    if (!source) return;
    this.unwatch ??= onShownChange((shown) => (shown ? this.engine?.back() : this.engine?.away()));
    this.become('loading');
    this.start(avplay() && this.speed === 1 ? 'plane' : 'page');
  }

  play() {
    this.wanted = true;
    this.engine?.play();
  }

  pause() {
    this.wanted = false;
    this.engine?.pause();
  }

  get currentTime() {
    return this.engine?.time() ?? 0;
  }

  set currentTime(seconds: number) {
    this.engine?.seek(seconds);
  }

  get duration() {
    return this.engine?.duration() ?? 0;
  }

  get playbackRate() {
    return this.speed;
  }

  set playbackRate(speed: number) {
    this.speed = speed;
    // Samsung's own player only knows whole speeds.
    if (this.engine?.under && speed !== 1) this.reopen('page');
    else this.engine?.rate(speed);
  }

  /** Puts the picture into a box on the page. */
  show(box: HTMLElement) {
    this.box = box;
    this.mount();
    return () => {
      this.unmount();
      this.box = undefined;
    };
  }

  fit(contentFit: 'contain' | 'cover' | 'fill') {
    this.video.style.objectFit = contentFit;
  }

  release() {
    this.listeners.clear();
    this.unwatch?.();
    this.unwatch = undefined;
    this.drop();
    this.wanted = false;
    this.playing = false;
    this.status = 'idle';
    screensaver(true);
  }
}

function plane() {
  const made = document.createElement('object');
  made.type = 'application/avplayer';
  made.style.cssText = 'position:absolute;left:0;top:0;width:100%;height:100%';
  return made;
}
