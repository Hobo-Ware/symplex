import type { Media, Stream } from '@web/lib/types';

export type Maker = 'apple' | 'android';

const PLAYS = {
  apple: { containers: ['mp4', 'mov', 'm4v'], video: ['h264', 'hevc'], audio: ['aac', 'mp3', 'ac3', 'eac3', 'alac', 'flac'] },
  android: { containers: ['mp4', 'mov', 'm4v', 'mkv', 'webm', 'mpegts'], video: ['h264', 'hevc', 'vp9', 'vp8', 'av1'], audio: ['aac', 'mp3', 'opus', 'flac', 'vorbis'] },
};

/** The kind of stream to ask the server for. Apple plays Dolby sound from transport pieces, but H.265 only from MP4 ones. */
export function piecesFor(maker: Maker, picture?: string) {
  if (maker === 'android') return { container: 'mp4', video: 'h264,hevc', audio: 'aac' };
  return picture === 'hevc' ? { container: 'mp4', video: 'h264,hevc', audio: 'aac' } : { container: 'mpegts', video: 'h264', audio: 'aac,ac3,eac3' };
}
const DEEP_H264 = 8;

const PICTURES = new Set(['pgs', 'vobsub', 'dvd_subtitle', 'hdmv_pgs_subtitle', 'dvb_subtitle']);
export const isPicture = (stream?: Stream) => !!stream && PICTURES.has(stream.codec);

/** Whether this device plays the file as it is. Anything else goes through the server, which also catches a wrong guess here. */
export function playsAsIs(media: Media, audio: Stream | undefined, maker: Maker) {
  const part = media.Part[0];
  const video = part?.Stream?.find((stream) => stream.streamType === 1);
  if (!part || media.Part.length > 1 || !video || !PLAYS[maker].containers.includes(media.container ?? '')) return false;
  if (!PLAYS[maker].video.includes(video.codec) || (video.codec === 'h264' && (video.bitDepth ?? DEEP_H264) > DEEP_H264)) return false;
  const tracks = part.Stream?.filter((stream) => stream.streamType === 2) ?? [];
  if (audio && tracks.length > 1 && audio.id !== (tracks.find((stream) => stream.default) ?? tracks[0])!.id) return false;
  return !audio || PLAYS[maker].audio.includes(audio.codec);
}
