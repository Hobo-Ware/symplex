import type { Media, Stream } from '@web/lib/types';

export type Maker = 'apple' | 'android' | 'samsung' | 'lg' | 'browser';

/** What the set in front of us can tell about itself. */
export type Panel = { year?: number; uhd?: boolean; decodes?: (type: string) => boolean };

const TYPES: Record<string, string> = {
  mkv: 'video/x-matroska',
  hevc: 'video/mp4; codecs="hvc1.1.6.L150.90"',
  av1: 'video/mp4; codecs="av01.0.08M.08"',
};

const TV = { containers: ['mp4', 'mov', 'm4v', 'mkv', 'mpegts'], video: ['h264', 'hevc', 'vp9', 'av1'], audio: ['aac', 'mp3', 'ac3', 'eac3'] };

const PLAYS = {
  apple: { containers: ['mp4', 'mov', 'm4v'], video: ['h264', 'hevc'], audio: ['aac', 'mp3', 'ac3', 'eac3', 'alac', 'flac'] },
  android: { containers: ['mp4', 'mov', 'm4v', 'mkv', 'webm', 'mpegts'], video: ['h264', 'hevc', 'vp9', 'vp8', 'av1'], audio: ['aac', 'mp3', 'opus', 'flac', 'vorbis'] },
  samsung: TV,
  lg: TV,
  browser: { containers: ['mp4', 'mov', 'm4v', 'mkv', 'webm'], video: ['h264', 'hevc', 'vp9', 'vp8', 'av1'], audio: ['aac', 'mp3', 'opus', 'flac', 'vorbis'] },
};

const decodes = (panel: Panel, name: string) => !!panel.decodes?.(TYPES[name]!);

/** The kind of stream to ask the server for. Apple plays Dolby sound from transport pieces, but H.265 only from MP4 ones. */
export function piecesFor(maker: Maker, picture?: string, panel: Panel = {}) {
  if (maker === 'android') return { container: 'mp4', video: 'h264,hevc', audio: 'aac' };
  const dolby = maker === 'samsung' || maker === 'lg';
  if (picture === 'hevc' && (maker !== 'browser' || decodes(panel, 'hevc'))) return { container: 'mp4', video: 'h264,hevc', audio: dolby ? 'ac3,eac3,aac,mp3' : 'aac' };
  // The server converts sound to the first kind listed, and Samsung promises no more than two AAC channels in a stream.
  return { container: 'mpegts', video: 'h264', audio: dolby ? 'ac3,eac3,aac,mp3' : maker === 'browser' ? 'aac,mp3' : 'aac,ac3,eac3' };
}
const DEEP_H264 = 8;
const DEEP_HEVC = 10;
const WIDEST_HD = 2048;
/** Tizen 6.5, sold from 2022, is the first that opens a file with more tracks than this. */
const MOST_TRACKS = 32;

const PICTURES = new Set(['pgs', 'vobsub', 'dvd_subtitle', 'hdmv_pgs_subtitle', 'dvb_subtitle']);
export const isPicture = (stream?: Stream) => !!stream && PICTURES.has(stream.codec);

function televisionPlays(media: Media, video: Stream, maker: 'samsung' | 'lg', panel: Panel) {
  const container = media.container!;
  const wide = (video.width ?? media.width ?? 0) > WIDEST_HD;
  if (video.codec === 'hevc' && ((video.bitDepth ?? 0) > DEEP_HEVC || (maker === 'samsung' && container === 'mov'))) return false;
  if (video.codec === 'av1' && !decodes(panel, 'av1')) return false;
  if (wide && panel.uhd === false) return false;
  if (maker === 'samsung') return !((panel.year ?? 2020) < 2022 && (media.Part[0]!.Stream?.length ?? 0) > MOST_TRACKS);
  if (video.codec === 'vp9' && container !== 'mkv') return false;
  return !wide || video.codec === 'hevc' || (video.codec === 'h264' && (video.frameRate ?? 0) < 31);
}

function browserPlays(media: Media, video: Stream, panel: Panel) {
  if (media.container === 'mkv' && !decodes(panel, 'mkv')) return false;
  return (video.codec !== 'hevc' && video.codec !== 'av1') || decodes(panel, video.codec);
}

/** Whether this device plays the file as it is. Anything else goes through the server, which also catches a wrong guess here. */
export function playsAsIs(media: Media, audio: Stream | undefined, maker: Maker, panel: Panel = {}) {
  const part = media.Part[0];
  const video = part?.Stream?.find((stream) => stream.streamType === 1);
  if (!part || media.Part.length > 1 || !video || !PLAYS[maker].containers.includes(media.container ?? '')) return false;
  if (!PLAYS[maker].video.includes(video.codec) || (video.codec === 'h264' && (video.bitDepth ?? DEEP_H264) > DEEP_H264)) return false;
  if ((maker === 'samsung' || maker === 'lg') && !televisionPlays(media, video, maker, panel)) return false;
  if (maker === 'browser' && !browserPlays(media, video, panel)) return false;
  const tracks = part.Stream?.filter((stream) => stream.streamType === 2) ?? [];
  if (audio && tracks.length > 1 && audio.id !== (tracks.find((stream) => stream.default) ?? tracks[0])!.id) return false;
  return !audio || PLAYS[maker].audio.includes(audio.codec);
}
