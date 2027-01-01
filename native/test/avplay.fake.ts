import type { AVPlay, Listener, State } from '../src/tv/video/avplay';

const ALLOWED: Record<string, State[]> = {
  open: ['NONE', 'IDLE'],
  prepareAsync: ['IDLE', 'READY'],
  play: ['READY', 'PLAYING', 'PAUSED'],
  pause: ['PLAYING', 'PAUSED'],
  seekTo: ['IDLE', 'READY', 'PLAYING', 'PAUSED'],
  setDisplayRect: ['IDLE', 'READY', 'PLAYING', 'PAUSED'],
  setDisplayMethod: ['IDLE', 'READY', 'PLAYING', 'PAUSED'],
  suspend: ['READY', 'PLAYING', 'PAUSED'],
  restoreAsync: ['NONE', 'PLAYING', 'PAUSED'],
};

class WebAPIException extends Error {
  constructor(
    name: 'InvalidStateError' | 'InvalidAccessError',
    call: string,
  ) {
    super(`${call}: ${name}`);
    this.name = name;
  }
}

/** Samsung's player as its documents describe it: a call it forbids throws, and answers come only when the test gives them. */
export function fakeAVPlay(duration = 600_000) {
  let state: State = 'NONE';
  let listener: Listener | undefined;
  let waiting: { call: string; done: () => void; failed: () => void } | undefined;
  const calls: string[] = [];

  function check(call: string) {
    calls.push(call);
    if (waiting && call !== 'close' && call !== 'stop') throw new WebAPIException('InvalidAccessError', `${call} while ${waiting.call} waits`);
    if (ALLOWED[call] && !ALLOWED[call]!.includes(state)) throw new WebAPIException('InvalidStateError', `${call} in ${state}`);
  }

  function wait(call: string, after: () => void, done: () => void, failed: () => void) {
    waiting = { call, done: () => (after(), done()), failed };
  }

  const av: AVPlay = {
    open: () => (check('open'), void (state = 'IDLE')),
    close: () => (check('close'), (waiting = undefined), void (state = 'NONE')),
    prepareAsync: (done, failed) => (check('prepareAsync'), wait('prepareAsync', () => (state = 'READY'), done, failed)),
    play: () => (check('play'), void (state = 'PLAYING')),
    pause: () => (check('pause'), void (state = 'PAUSED')),
    stop: () => (check('stop'), (waiting = undefined), void (state = state === 'NONE' ? 'NONE' : 'IDLE')),
    seekTo: (_at, done, failed) => (check('seekTo'), wait('seekTo', () => {}, done, failed)),
    suspend: () => check('suspend'),
    restoreAsync: (_url, _at, _prepare, done, failed) => (check('restoreAsync'), wait('restoreAsync', () => (state = 'PLAYING'), done, failed)),
    setDisplayRect: () => check('setDisplayRect'),
    setDisplayMethod: () => check('setDisplayMethod'),
    setListener: (next) => (check('setListener'), void (listener = next)),
    getState: () => state,
    getDuration: () => duration,
  };

  const answer = (how: 'done' | 'failed') => {
    const now = waiting;
    if (!now) throw new Error('Nothing is waiting for an answer');
    waiting = undefined;
    now[how]();
  };

  return {
    av,
    calls,
    state: () => state,
    waitingFor: () => waiting?.call,
    answer: () => answer('done'),
    refuse: () => answer('failed'),
    tell: () => listener!,
  };
}
