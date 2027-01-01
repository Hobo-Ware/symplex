import { bitrate, resolution } from '@web/lib/format';
import type { Item, Marker, Stream } from '@web/lib/types';
import { type Cue, cuesAt, parseCues } from '@web/player/subtitles';
import { router } from 'expo-router';
import { useVideoPlayer } from 'expo-video';
import { useEffect, useMemo, useRef, useState } from 'react';
import { AppState } from 'react-native';
import { nameOf, stillOf } from '../lib/facts';
import { picture } from '../lib/items';
import { prefs, setPrefs } from '../lib/prefs';
import { expire, get, link, load as fetchPage, session as server, tellServer } from '../lib/server';
import { useStore } from '../lib/store';
import { tv } from '../look/sizes';
import { chooseStream, languageEntries, streamsOf } from '../lib/title';
import { type Entry, openSheet } from '../parts/Sheet';
import { toast } from '../parts/Toasts';
import { UNREACHED } from '../tv/video/engine';
import { whenClosed } from './closing';
import { isPicture, playsAsIs } from './plays';
import { fileAddress, maker, panel, QUALITIES, type Quality, stopAddress, streamAddress } from './source';

const TICK = 0.25;
const REPORT_EVERY = 9500;
const CLOSE_ENOUGH = 3;
const END_ZONE = 15;
const LAST_MOMENT = 0.3;
const DARK = 600;
const HOME_WAITS = 1000;
const SPEEDS = [0.75, 1, 1.25, 1.5, 2];
// LG's player has no other speed than normal for an app.
const SPEED_CHOICE = maker !== 'lg';
const QUALITY_LABEL = SPEED_CHOICE ? 'Quality and speed' : 'Quality';

const pause = (ms: number) => new Promise((done) => setTimeout(done, ms));

const newSession = () => Math.random().toString(36).slice(2, 12) + Date.now().toString(36);

/** Playing one title after another: what to load, where it stands, and what the server hears about it. */
export function useWatch(first: string, from?: string) {
  const [id, setId] = useState(first);
  const [item, setItem] = useState<Item>();
  const [queue, setQueue] = useState<Item[]>([]);
  const [failure, setFailure] = useState('');
  const [time, setTime] = useState(0);
  const [buffered, setBuffered] = useState(0);
  const [length, setLength] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [waiting, setWaiting] = useState(true);
  const [shown, setShown] = useState(false);
  const [speed, setSpeedNow] = useState(1);
  const [cues, setCues] = useState<Cue[]>([]);
  const [shift, setShift] = useState(0);
  const [stayed, setStayed] = useState(false);
  const [over, setOver] = useState(false);
  const { quality: wantedQuality, subtitleSize, autoplay } = useStore(prefs, (now) => now);
  const quality = QUALITIES.find((entry) => entry.label === wantedQuality);

  const run = useRef({ session: newSession(), streamed: false, aim: 0, aimed: false, lastReport: 0, time: 0, length: 0, playing: false, item: undefined as Item | undefined, over: false, left: false, open: false, start: from === undefined ? undefined : Number(from) / 1000 });
  const now = run.current;

  const player = useVideoPlayer(null, (made) => {
    made.timeUpdateEventInterval = TICK;
    made.preservesPitch = true;
    made.keepScreenOnWhilePlaying = true;
  });

  const media = item?.Media?.[0];
  const part = media?.Part[0];
  const subtitle = streamsOf(item, 3).find((stream) => stream.selected);

  const report = (of: Item, state: 'playing' | 'paused' | 'stopped' | 'buffering') => ({ ratingKey: of.ratingKey, key: of.key, state, time: Math.round(now.time * 1000), duration: Math.round(now.length * 1000), 'X-Plex-Session-Identifier': now.session });

  function tell(state: 'playing' | 'paused' | 'stopped' | 'buffering') {
    if (!now.open || !now.item || !now.length) return;
    now.lastReport = Date.now();
    const about = now.session;
    return tellServer(report(now.item, state)).then((reason) => {
      if (!reason || about !== now.session) return;
      player.pause();
      endStream();
      setFailure(reason);
    });
  }

  /** The last word about a session. A late pause or beat would list it as playing again. */
  function close() {
    const told = tell('stopped');
    now.open = false;
    return told;
  }

  function endStream() {
    if (now.streamed) void fetch(stopAddress(now.session)).catch(() => {});
    now.streamed = false;
  }

  async function load(target: Item, at: number, viaServer = false, asked: Quality | undefined = quality) {
    const file = target.Media?.[0];
    if (!file) return setFailure('This title has no file to play.');
    close();
    endStream();
    if (now.item) now.session = newSession();
    now.open = true;
    now.item = target;
    now.length = (file.duration ?? target.duration ?? 0) / 1000;
    now.time = at;
    now.aim = at;
    now.aimed = at < 1;
    now.over = false;
    setOver(false);
    setItem(target);
    setLength(now.length);
    setTime(at);
    setBuffered(at);
    setWaiting(true);
    setFailure('');
    const audio = streamsOf(target, 2).find((stream) => stream.selected) ?? streamsOf(target, 2)[0];
    const read = streamsOf(target, 3).find((stream) => stream.selected);
    now.streamed = viaServer || !!asked || isPicture(read) || !playsAsIs(file, audio, maker, panel());
    const uri = now.streamed ? streamAddress(target, { session: now.session, media: 0, quality: asked, subtitle: read, offset: at }) : fileAddress(file);
    const artwork = picture(stillOf(target), 640, 360);
    try {
      await player.replaceAsync({ uri, contentType: now.streamed ? 'hls' : 'progressive', metadata: { title: target.title, artist: target.grandparentTitle ?? server.get().name, ...(artwork ? { artwork } : {}) } });
      player.playbackRate = speed;
      player.play();
    } catch (error) {
      setFailure((error as Error).message);
    }
  }

  async function start(which: string, at?: number) {
    setFailure('');
    setShown(false);
    try {
      const found = (await get(`/library/metadata/${which}`, { includeChapters: 1, includeMarkers: 1 })).Metadata?.[0];
      if (!found) throw new Error('This title is gone.');
      await load(found, at ?? (found.viewOffset ?? 0) / 1000);
      if (found.type === 'episode' && found.grandparentRatingKey && !queue.length) setQueue((await get(`/library/metadata/${found.grandparentRatingKey}/allLeaves`)).Metadata ?? []);
    } catch (error) {
      setFailure((error as Error).message);
    }
  }

  const place = queue.findIndex((entry) => entry.ratingKey === item?.ratingKey);
  const next = place >= 0 ? queue[place + 1] : undefined;

  function change(target: Item) {
    close();
    player.pause();
    setCues([]);
    setStayed(false);
    setShift(0);
    setId(target.ratingKey);
    void start(target.ratingKey, target.viewOffset ? target.viewOffset / 1000 : 0);
  }

  function finish() {
    if (now.over) return;
    now.over = true;
    now.time = now.length;
    if (next && !stayed && autoplay) return change(next);
    if (!tv) return leave();
    void goDark();
  }

  async function goDark() {
    setOver(true);
    const told = Promise.resolve(close()).then(() => fetchPage('/hubs/promoted', { count: 24, includeMeta: 0 }));
    await Promise.all([pause(DARK), Promise.race([told, pause(HOME_WAITS)])]);
    if (now.left) return;
    // The page change keeps a film's last picture, which would come back over the dark.
    void player.replaceAsync(null);
    leave();
  }

  function leave() {
    if (router.canGoBack()) router.back();
    else router.replace('/');
  }

  const steps = useRef({ finish, tell, close });
  steps.current = { finish, tell, close };

  useEffect(() => {
    void start(first, now.start);
    const watching = [
      player.addListener('timeUpdate', ({ currentTime, bufferedPosition }) => {
        if (!now.aimed) return;
        now.time = currentTime;
        setTime(currentTime);
        setBuffered(Math.max(currentTime, bufferedPosition));
        if (currentTime > 0) setShown(true);
      }),
      player.addListener('playingChange', ({ isPlaying }) => {
        // A file that ran out says it paused before it says it ended.
        if (tv && !isPlaying && player.duration > 0 && player.currentTime >= player.duration - LAST_MOMENT) return;
        now.playing = isPlaying;
        setPlaying(isPlaying);
        steps.current.tell(isPlaying ? 'playing' : 'paused');
      }),
      player.addListener('statusChange', ({ status, error }) => {
        setWaiting(status === 'loading');
        if (status === 'readyToPlay') {
          if (player.duration > 1 && !now.streamed) setLength((now.length = player.duration));
          if (!now.aimed) {
            now.aimed = true;
            if (Math.abs(player.currentTime - now.aim) > CLOSE_ENOUGH) player.currentTime = now.aim;
          }
        }
        if (status !== 'error' || !now.item) return;
        if (!now.streamed && error?.message !== UNREACHED) void load(now.item, now.time, true);
        else setFailure(error?.message ?? 'This file did not play.');
      }),
      player.addListener('playToEnd', () => now.aimed && now.time > now.length - END_ZONE && steps.current.finish()),
    ];
    const beat = setInterval(() => {
      if (Date.now() - now.lastReport > REPORT_EVERY) steps.current.tell(now.playing ? 'playing' : 'paused');
    }, 1000);
    const away = AppState.addEventListener('change', (state) => state === 'background' && steps.current.tell('paused'));
    const closed = whenClosed(() => {
      if (!now.open || !now.item || !now.length) return [];
      now.open = false;
      return [link('/:/timeline', report(now.item, 'stopped')), ...(now.streamed ? [stopAddress(now.session)] : [])];
    });
    return () => {
      now.left = true;
      closed();
      for (const one of watching) one.remove();
      clearInterval(beat);
      away.remove();
      steps.current.close();
      endStream();
      setTimeout(expire, 400);
    };
  }, []);

  useEffect(() => {
    setCues([]);
    if (!subtitle || isPicture(subtitle)) return;
    let wanted = true;
    void fetch(link(`/library/streams/${subtitle.id}`, { format: 'vtt', encoding: 'utf-8' }))
      .then(async (answer) => {
        if (!answer.ok) throw new Error('These subtitles did not load');
        const parsed = parseCues(await answer.text());
        if (wanted) setCues(parsed);
      })
      .catch((error: Error) => wanted && toast(error.message));
    return () => void (wanted = false);
  }, [subtitle?.id]);

  function seek(seconds: number) {
    if (now.over) return;
    const target = Math.min(Math.max(0, seconds), Math.max(0, now.length - 1));
    now.time = target;
    setTime(target);
    player.currentTime = target;
    if (target < endingAt) setStayed(false);
    tell(now.playing ? 'playing' : 'paused');
  }

  async function pick(kind: 2 | 3, stream: Stream | null) {
    if (!item) return;
    try {
      const changed = await chooseStream(item, kind, stream);
      if (!changed) return;
      if (kind === 2 || isPicture(subtitle) || isPicture(stream ?? undefined)) await load(changed, now.time, now.streamed);
      else {
        now.item = changed;
        setItem(changed);
      }
    } catch (error) {
      toast((error as Error).message);
    }
  }

  const marks = item?.Marker ?? [];
  const credits = marks.find((mark) => mark.type === 'credits' && mark.final !== false);
  const endingAt = credits ? credits.startTimeOffset / 1000 : length > 300 ? length - 25 : length - 8;
  const marker: Marker | undefined = marks.find((mark) => time * 1000 >= mark.startTimeOffset && time * 1000 < mark.endTimeOffset - 1000);
  const chapters = item?.Chapter ?? [];
  const lines = useMemo(() => cuesAt(cues, time - shift), [cues, time, shift]);

  const openLanguages = () =>
    item &&
    openSheet({
      title: 'Audio and subtitles',
      entries: [
        ...languageEntries(item, (kind, stream) => void pick(kind, stream)),
        ...(cues.length
          ? ([
              { heading: 'Subtitle look' },
              { label: 'Larger text', icon: 'plus', run: () => setPrefs({ subtitleSize: Math.min(2, subtitleSize + 0.15) }) },
              { label: 'Smaller text', icon: 'minus', run: () => setPrefs({ subtitleSize: Math.max(0.6, subtitleSize - 0.15) }) },
              { label: 'Show later', note: shift ? `${shift > 0 ? '+' : ''}${shift.toFixed(1)} s now` : undefined, icon: 'forward', run: () => setShift(shift + 0.5) },
              { label: 'Show earlier', icon: 'rewind', run: () => setShift(shift - 0.5) },
            ] satisfies Entry[])
          : []),
      ],
    });

  const openQuality = () => {
    const tall = media?.height ?? 0;
    const allowed = QUALITIES.filter((entry) => Number(entry.resolution.split('x')[1]) <= Math.max(tall, 240) && entry.kbps < Math.max(media?.bitrate ?? 1e9, 400));
    const choose = (entry?: Quality) => () => {
      setPrefs({ quality: entry?.label ?? '' });
      if (item) void load(item, now.time, false, entry);
    };
    const speeds: Entry[] = [
      { heading: 'Speed' },
      ...SPEEDS.map((value) => ({
        label: value === 1 ? 'Normal' : `${value}×`,
        on: speed === value,
        run: () => {
          setSpeedNow(value);
          player.playbackRate = value;
        },
      })),
    ];
    openSheet({
      title: QUALITY_LABEL,
      entries: [
        { heading: 'Quality' },
        { label: 'Original', note: [resolution(media), bitrate(media?.bitrate), now.streamed ? 'through the server' : 'straight from the file'].filter(Boolean).join(' · '), on: !quality, run: choose() },
        ...allowed.map((entry) => ({ label: entry.label, note: entry.note, on: quality?.label === entry.label, run: choose(entry) })),
        ...(SPEED_CHOICE ? speeds : []),
      ],
    });
  };

  const openChapters = () => openSheet({ title: 'Chapters', entries: chapters.map((chapter, n) => ({ label: chapter.tag || `Chapter ${n + 1}`, on: time * 1000 >= chapter.startTimeOffset && time * 1000 < (chapters[n + 1]?.startTimeOffset ?? Infinity), run: () => seek(chapter.startTimeOffset / 1000) })) });

  return {
    id,
    player,
    item,
    failure,
    time,
    length,
    buffered,
    playing,
    over,
    waiting: waiting && !failure,
    shown,
    lines,
    subtitleSize,
    chapters,
    marker,
    next,
    ending: !!next && autoplay && !stayed && length > 30 && time >= endingAt,
    left: Math.max(0, length - time),
    stay: () => setStayed(true),
    toggle: () => (now.over ? undefined : player.playing ? player.pause() : player.play()),
    seek,
    jump: (by: number) => seek(now.time + by),
    change,
    leave,
    retry: () => (item ? void load(item, now.time, now.streamed) : void start(id)),
    openLanguages,
    openQuality,
    qualityLabel: QUALITY_LABEL,
    openChapters,
    previewAt: part?.indexes ? (seconds: number) => link(`/library/parts/${part.id}/indexes/sd/${Math.floor(seconds / 2) * 2000}`) : undefined,
    chapterAt: (seconds: number) => chapters.findLast((chapter) => chapter.startTimeOffset <= seconds * 1000)?.tag,
    heading: item ? { title: nameOf(item), episode: item.type === 'episode' } : undefined,
  };
}

export type Watch = ReturnType<typeof useWatch>;
