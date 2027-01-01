import { type Engine, FAILED, type Heard, OPEN_WAIT, UNREACHED } from './engine';

export type State = 'NONE' | 'IDLE' | 'READY' | 'PLAYING' | 'PAUSED';
type Done = () => void;
type Failed = (error?: unknown) => void;

/** The part of Samsung's player that is used here. Times are in milliseconds. */
export type AVPlay = {
  open(url: string): void;
  close(): void;
  prepareAsync(done: Done, failed: Failed): void;
  play(): void;
  pause(): void;
  stop(): void;
  seekTo(at: number, done: Done, failed: Failed): void;
  suspend(): void;
  restoreAsync(url: string, at: number, prepare: boolean, done: Done, failed: Failed): void;
  setDisplayRect(x: number, y: number, width: number, height: number): void;
  setDisplayMethod(method: string): void;
  setListener(listener: Listener): void;
  getState(): State;
  getDuration(): number;
};

export type Listener = {
  onbufferingstart(): void;
  onbufferingcomplete(): void;
  oncurrentplaytime(at: number): void;
  onstreamcompleted(): void;
  onerror(kind: string): void;
};

export function avplayEngine(av: AVPlay, element: HTMLElement, heard: Heard): Engine {
  let address = '';
  let wanted = false;
  let preparing = false;
  /** A jump or a return is under way, and the set takes no other call until it has answered. */
  let busy = false;
  let hidden = false;
  let suspended = false;
  let closed = false;
  let next: number | null = null;
  let at = 0;
  let patience: ReturnType<typeof setTimeout> | undefined;

  const state = () => av.getState();
  const started = () => state() === 'PLAYING' || state() === 'PAUSED';

  const fail = (message = FAILED) => {
    clearTimeout(patience);
    if (!closed) heard.failed(message);
  };

  const carefully = (run: () => void) => {
    try {
      run();
    } catch {
      fail();
    }
  };

  function settle() {
    if (closed || busy || preparing) return;
    if (hidden) return putAway();
    if (suspended) return bringBack();
    if (next !== null && state() !== 'IDLE' && state() !== 'NONE') return jump(next);
    carefully(() => {
      if (wanted && (state() === 'READY' || started())) {
        if (state() !== 'PLAYING') av.play();
        heard.playing(true);
      } else if (!wanted && state() === 'PLAYING') {
        av.pause();
        heard.playing(false);
      }
    });
  }

  function jump(seconds: number) {
    next = null;
    at = seconds;
    busy = true;
    const done = () => {
      if (closed) return;
      busy = false;
      heard.stalled(false);
      heard.moved();
      settle();
    };
    try {
      av.seekTo(Math.round(seconds * 1000), done, done);
    } catch {
      done();
    }
  }

  function prepare(again: boolean) {
    preparing = true;
    const done = () => {
      if (closed) return;
      clearTimeout(patience);
      preparing = false;
      heard.ready();
      settle();
    };
    const failed = () => {
      if (closed) return;
      // Some older sets refuse the first time and take the same file the second.
      if (!again) return fail();
      carefully(() => {
        av.stop();
        prepare(false);
      });
    };
    av.prepareAsync(done, failed);
  }

  function load() {
    if (state() !== 'NONE') av.close();
    av.open(address);
    av.setListener({
      onbufferingstart: () => !closed && heard.stalled(true),
      onbufferingcomplete: () => !closed && heard.stalled(false),
      oncurrentplaytime: (time) => {
        if (closed || busy || next !== null) return;
        at = time / 1000;
        heard.moved();
      },
      onstreamcompleted: () => {
        if (closed) return;
        wanted = false;
        av.stop();
        heard.playing(false);
        heard.ended();
      },
      onerror: (kind) => fail(kind === 'PLAYER_ERROR_CONNECTION_FAILED' ? UNREACHED : FAILED),
    });
    av.setDisplayRect(0, 0, 1920, 1080);
    av.setDisplayMethod('PLAYER_DISPLAY_MODE_LETTER_BOX');
    prepare(true);
  }

  function putAway() {
    if (suspended || (!started() && state() !== 'READY')) return;
    carefully(() => {
      av.suspend();
      suspended = true;
    });
  }

  function reload() {
    suspended = false;
    next = at || null;
    carefully(load);
  }

  function bringBack() {
    busy = true;
    const done = () => {
      if (closed) return;
      busy = false;
      suspended = false;
      settle();
    };
    const failed = () => {
      if (closed) return;
      busy = false;
      reload();
    };
    try {
      av.restoreAsync(address, Math.round(at * 1000), false, done, failed);
    } catch {
      failed();
    }
  }

  return {
    element,
    under: true,
    open(uri, pieces) {
      address = uri;
      closed = false;
      if (!pieces) patience = setTimeout(() => fail(), OPEN_WAIT);
      load();
    },
    play() {
      wanted = true;
      settle();
    },
    pause() {
      wanted = false;
      settle();
    },
    seek(seconds) {
      next = seconds;
      at = seconds;
      heard.moved();
      settle();
    },
    rate() {},
    time: () => next ?? at,
    duration: () => (state() === 'NONE' || state() === 'IDLE' ? 0 : av.getDuration() / 1000),
    buffered: () => next ?? at,
    away() {
      hidden = true;
      wanted = false;
      heard.playing(false);
      settle();
    },
    back() {
      hidden = false;
      settle();
    },
    close() {
      closed = true;
      clearTimeout(patience);
      try {
        av.stop();
      } catch {}
      try {
        av.close();
      } catch {}
    },
  };
}
